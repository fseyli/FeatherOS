package dev.featheros.client.network

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import dev.featheros.client.security.TokenStore
import java.util.concurrent.Executors

/**
 * Discovers Feather OS servers on the local Wi-Fi via Android NsdManager (`_feather._tcp.`)
 * and handles seamless LAN -> Tailscale/WireGuard VPN fallback.
 */
object ServerDiscovery {
    const val SERVICE_TYPE = "_feather._tcp."

    fun normalizeUrl(raw: String?): String? {
        val trimmed = raw?.trim()?.trimEnd('/') ?: return null
        if (trimmed.isEmpty()) return null
        return when {
            trimmed.startsWith("http://") || trimmed.startsWith("https://") -> trimmed
            trimmed.contains(":") -> "http://$trimmed"
            else -> "http://$trimmed:8080"
        }
    }

    /** Stream discovered LAN Feather servers via NsdManager (`<500ms` typical LAN resolution). */
    fun discoverLan(context: Context): Flow<List<DiscoveredServer>> = callbackFlow {
        val nsd = context.applicationContext.getSystemService(Context.NSD_SERVICE) as? NsdManager
        if (nsd == null) {
            trySend(emptyList())
            close()
            return@callbackFlow
        }

        val found = LinkedHashMap<String, DiscoveredServer>()
        val executor = Executors.newSingleThreadExecutor()

        val discoveryListener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(regType: String) {}
            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                trySend(found.values.toList())
            }
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {}

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                if (!serviceInfo.serviceType.contains("_feather")) return
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                    nsd.registerServiceInfoCallback(
                        serviceInfo,
                        executor,
                        object : NsdManager.ServiceInfoCallback {
                            override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {}
                            override fun onServiceUpdated(info: NsdServiceInfo) {
                                val host = info.hostAddresses.firstOrNull { !it.isLoopbackAddress }?.hostAddress ?: return
                                val port = if (info.port > 0) info.port else 8080
                                val url = "http://$host:$port"
                                found[url] = DiscoveredServer(
                                    name = info.serviceName.ifBlank { "Feather OS" },
                                    host = host,
                                    port = port,
                                    url = url,
                                )
                                trySend(found.values.toList())
                            }
                            override fun onServiceLost() {}
                            override fun onServiceInfoCallbackUnregistered() {}
                        },
                    )
                } else {
                    @Suppress("DEPRECATION")
                    nsd.resolveService(
                        serviceInfo,
                        object : NsdManager.ResolveListener {
                            override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {}
                            override fun onServiceResolved(info: NsdServiceInfo) {
                                val host = info.host?.hostAddress ?: return
                                val port = if (info.port > 0) info.port else 8080
                                val url = "http://$host:$port"
                                found[url] = DiscoveredServer(
                                    name = info.serviceName.ifBlank { "Feather OS" },
                                    host = host,
                                    port = port,
                                    url = url,
                                )
                                trySend(found.values.toList())
                            }
                        },
                    )
                }
            }

            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                found.values.removeAll { it.name == serviceInfo.serviceName }
                trySend(found.values.toList())
            }
        }

        runCatching {
            nsd.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discoveryListener)
        }

        awaitClose {
            runCatching { nsd.stopServiceDiscovery(discoveryListener) }
            executor.shutdownNow()
        }
    }

    /**
     * Home first, then away:
     * 1. Probes the saved home-network (LAN) address first (1.2 s timeout).
     * 2. Falls back to the remote address — a plain HTTPS URL such as a
     *    Tailscale Funnel or Cloudflare Tunnel link — so no VPN app is needed on
     *    the phone and an ad blocker like AdGuard can keep its VPN slot.
     *    (A Tailscale 100.x address still works if Tailscale happens to be on.)
     */
    /**
     * [resolveEndpoint] plus self-repair: on Wi-Fi, when the home address is
     * missing or no longer answers (signed in away from home, new IP after a
     * router restart), find the server on this network and remember it, so
     * uploads go straight over Wi-Fi instead of out through the remote address.
     */
    suspend fun resolve(context: Context, api: FeatherApiClient, store: TokenStore): ActiveEndpoint {
        val p = store.getProfile()
        val ep = resolveEndpoint(api, p.lanUrl, p.vpnUrl)
        if (ep.routeKind == RouteKind.LAN || !onWifi(context)) return ep
        val home = learnHomeAddress(context, store) ?: return ep
        val health = api.probeHealth(home) ?: return ep
        return ActiveEndpoint(home, RouteKind.LAN, health.version)
    }

    private val learnLock = Mutex()
    @Volatile private var lastLearnAt = 0L
    @Volatile private var learned: String? = null

    /** Looks for this account's server on the current Wi-Fi; saves and returns its address. */
    suspend fun learnHomeAddress(context: Context, store: TokenStore): String? = learnLock.withLock {
        val now = System.currentTimeMillis()
        if (now - lastLearnAt < 2 * 60_000) return@withLock learned
        lastLearnAt = now
        learned = null
        val token = store.loadToken() ?: return@withLock null
        val found = withTimeoutOrNull(5_000) {
            discoverLan(context).first { list -> list.any { ':' !in it.host } }
        }.orEmpty().filter { ':' !in it.host }
        for (server in found) {
            // Only our own server accepts this phone's key.
            if (runCatching { MediaApi().profile(server.url, token) }.isSuccess) {
                store.updateLanUrl(server.url)
                learned = server.url
                return@withLock server.url
            }
        }
        null
    }

    /** True when any connection is Wi-Fi (also behind a VPN app such as AdGuard). */
    @Suppress("DEPRECATION")
    private fun onWifi(context: Context): Boolean {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return false
        return cm.allNetworks.any { cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true }
    }

    suspend fun resolveEndpoint(
        api: FeatherApiClient,
        lanUrl: String?,
        vpnUrl: String?,
    ): ActiveEndpoint = withContext(Dispatchers.IO) {
        val normLan = normalizeUrl(lanUrl)
        if (normLan != null) {
            val health = api.probeHealth(normLan)
            if (health != null) {
                return@withContext ActiveEndpoint(normLan, RouteKind.LAN, health.version)
            }
        }
        val normVpn = normalizeUrl(vpnUrl)
        if (normVpn != null) {
            val health = api.probeHealth(normVpn)
            if (health != null) {
                return@withContext ActiveEndpoint(normVpn, RouteKind.VPN, health.version)
            }
        }
        ActiveEndpoint(normLan ?: normVpn ?: "", RouteKind.OFFLINE, null)
    }
}
