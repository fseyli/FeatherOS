package dev.featheros.client.ui.v3

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.featheros.client.network.ActiveEndpoint
import dev.featheros.client.widget.StatusWidget
import dev.featheros.client.network.ContainerInfo
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.PeerDevice
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.network.TelemetrySnapshot
import dev.featheros.client.network.TrustSummaryResponse
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.workers.PeerDropReceiver
import dev.featheros.client.workers.PeerDropWorker
import dev.featheros.client.workers.SavedFile
import dev.featheros.client.media.MusicPlayer
import dev.featheros.client.ui.v3.media.Chrome
import dev.featheros.client.ui.v3.media.GalleryScreen
import dev.featheros.client.ui.v3.media.MiniPlayer
import dev.featheros.client.ui.v3.media.MoviesScreen
import dev.featheros.client.ui.v3.media.MusicScreen
import dev.featheros.client.ui.v3.media.NowPlaying
import dev.featheros.client.ui.v3.media.rememberMedia
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

enum class Tab(val label: String, val icon: String) {
    HOME("Home", "grid"), FILES("Files", "folder"), PHOTOS("Photos", "app-gallery"), PEERDROP("PeerDrop", "peer"), SERVER("Server", "server"),
}

/** Everything the screens read; refreshed while the app is open. */
class ServerState {
    var endpoint by mutableStateOf(ActiveEndpoint("", RouteKind.OFFLINE))
    var snap by mutableStateOf<TelemetrySnapshot?>(null)
    var trust by mutableStateOf<TrustSummaryResponse?>(null)
    var containers by mutableStateOf<List<ContainerInfo>>(emptyList())
    var peers by mutableStateOf<List<PeerDevice>>(emptyList())
    var received by mutableStateOf<List<SavedFile>>(emptyList())
    var error by mutableStateOf<String?>(null)
    val online get() = snap != null && endpoint.routeKind != RouteKind.OFFLINE
}

@Composable
fun FeatherApp(store: TokenStore, api: FeatherApiClient, requestedTab: String? = null) {
    var paired by remember { mutableStateOf(store.isPaired()) }
    if (!paired) {
        SignInScreen(store, api, onPaired = { paired = true })
        return
    }
    val context = LocalContext.current
    val state = remember { ServerState() }
    var tab by remember { mutableStateOf(Tab.HOME) }
    val scope = rememberCoroutineScope()

    // Music and Movies open full screen over the tabs.
    var app by remember { mutableStateOf<String?>(null) }
    var nowPlaying by remember { mutableStateOf(false) }
    val media = rememberMedia(store, state)
    LaunchedEffect(media.ctx) {
        val ctx = media.ctx ?: return@LaunchedEffect
        MusicPlayer.onPlayed = { t, secs -> scope.launch { runCatching { ctx.send("POST", "/music/plays", mapOf("itemId" to t.id, "seconds" to secs)) } } }
    }

    // The home-screen widget (or the music notification) can open a tab directly.
    LaunchedEffect(requestedTab) {
        when (requestedTab) {
            "music", "movies" -> app = requestedTab
            else -> Tab.entries.firstOrNull { it.name.equals(requestedTab, ignoreCase = true) }?.let { tab = it }
        }
    }
    val open: (String) -> Unit = { if (it == "photos") tab = Tab.PHOTOS else app = it }

    LaunchedEffect(Unit) {
        PeerDropWorker.schedule(context)
        dev.featheros.client.workers.PresenceWorker.schedule(context)
    }

    // Live telemetry every 4 s; the rest every 30 s.
    LaunchedEffect(Unit) {
        var tick = 0
        while (true) {
            val token = store.loadToken() ?: break
            val profile = store.getProfile()
            if (tick % 6 == 0 || state.endpoint.routeKind == RouteKind.OFFLINE) {
                state.endpoint = ServerDiscovery.resolve(context, api, store)
            }
            val url = state.endpoint.url
            if (state.endpoint.routeKind == RouteKind.OFFLINE || url.isBlank()) {
                if (tick % 6 == 0) StatusWidget.publish(context, false, null)
                state.snap = null
                state.error = "Can't reach ${profile.serverName}. Check the home network or your remote address."
            } else {
                api.fetchSnapshot(url, token)
                    .onSuccess {
                        state.snap = it
                        state.error = null
                        if (tick % 6 == 0) StatusWidget.publish(context, true, it)
                        store.updateServerName(it.host.hostname)
                    }
                    .onFailure { state.error = it.message }
                if (tick % 6 == 0) {
                    // Marked lost from another device: clear Feather's data here and sign out.
                    if (Together.wipeIfLost(context, store, url)) {
                        paired = false
                        break
                    }
                    reportPresence(context, store, url, state.endpoint.routeKind == RouteKind.LAN)
                    api.fetchTrustSummary(url, token).onSuccess { state.trust = it }
                    api.fetchContainers(url, token).onSuccess { state.containers = it }
                    api.peerDevices(url, token).onSuccess { state.peers = it }
                    val got = PeerDropReceiver.receiveAll(context, api)
                    if (got.isNotEmpty()) {
                        state.received = got + state.received
                        PeerDropReceiver.notify(context, got)
                    }
                }
            }
            tick++
            delay(4000)
        }
    }

    BackHandler(enabled = tab != Tab.HOME && app == null) { tab = Tab.HOME }

    Box(Modifier.fillMaxSize().background(C.Ground)) {
        // Shared-axis X: the new tab slides in from the side it sits on in the bar.
        AnimatedContent(
            tab,
            transitionSpec = {
                val dir = if (targetState.ordinal > initialState.ordinal) 1 else -1
                val enter = tween<androidx.compose.ui.unit.IntOffset>(FeatherMotion.SLOW, easing = FeatherMotion.EaseOut)
                (slideInHorizontally(enter) { dir * it / 8 } + fadeIn(tween(FeatherMotion.BASE, delayMillis = 60))) togetherWith
                    (slideOutHorizontally(tween(FeatherMotion.BASE, easing = FeatherMotion.EaseOut)) { -dir * it / 10 } + fadeOut(tween(FeatherMotion.FAST)))
            },
            label = "tab",
        ) { t ->
            when (t) {
                Tab.HOME -> HomeScreen(store, api, state, onTab = { tab = it }, onOpen = open)
                Tab.FILES -> FilesScreen(store, api, state)
                Tab.PHOTOS -> GalleryScreen(store, state) { header -> PhotosScreen(store, state, header) }
                Tab.PEERDROP -> PeerDropScreen(store, api, state)
                Tab.SERVER -> ServerScreen(store, api, state, onSignOut = {
                    store.clearToken()
                    paired = false
                })
            }
        }
        when (app) {
            "music" -> MusicScreen(store, state, onClose = { app = null })
            "movies" -> MoviesScreen(store, state, onClose = { app = null })
        }
        if (Chrome.fullScreen == 0) Column(Modifier.align(Alignment.BottomCenter)) {
            MiniPlayer(media.ctx, if (app != null) Modifier.navigationBarsPadding().padding(bottom = 12.dp) else Modifier) { nowPlaying = true }
            if (app == null) TabBar(tab, onSelect = { tab = it })
        }
        if (nowPlaying) NowPlaying(media.ctx, onClose = { nowPlaying = false })
        HandoffBanner(store, state, media)
        ApprovalWatcher(store, state)
    }
}

/** M §4.10 — floating white pill tab bar. */
@Composable
fun TabBar(current: Tab, onSelect: (Tab) -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier
            .fillMaxWidth()
            .background(Brush.verticalGradient(listOf(Color.Transparent, C.Ground, C.Ground)))
            .navigationBarsPadding()
            .padding(start = 16.dp, end = 16.dp, top = 22.dp, bottom = 18.dp),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .shadow(16.dp, CircleShape, ambientColor = Color(0x22171716), spotColor = Color(0x22171716))
                .clip(CircleShape)
                .background(C.Surface.copy(alpha = 0.94f))
                .border(1.dp, C.Line, CircleShape)
                .padding(6.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // The black pill grows into the chosen tab and out of the old one, so it reads as sliding across.
            Tab.entries.forEach { t ->
                val active = t == current
                val bg by animateColorAsState(if (active) C.Fill else Color.Transparent, tween(FeatherMotion.BASE, easing = FeatherMotion.EaseOut), label = "tabBg")
                val fg by animateColorAsState(if (active) C.OnFill else C.Body, tween(FeatherMotion.BASE), label = "tabFg")
                Row(
                    Modifier
                        .height(48.dp)
                        .clip(CircleShape)
                        .background(bg)
                        .pressable({ onSelect(t) })
                        .animateContentSize(tween(FeatherMotion.SLOW, easing = FeatherMotion.EaseOut))
                        .padding(horizontal = 13.5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    LineIcon(t.icon, size = 21.dp, color = fg)
                    AnimatedVisibility(
                        active,
                        enter = expandHorizontally(tween(FeatherMotion.SLOW, easing = FeatherMotion.EaseOut)) + fadeIn(tween(FeatherMotion.BASE, delayMillis = 80)),
                        exit = shrinkHorizontally(tween(FeatherMotion.BASE, easing = FeatherMotion.EaseOut)) + fadeOut(tween(FeatherMotion.FAST)),
                    ) {
                        T(t.label, size = 13.sp, weight = FontWeight.SemiBold, color = fg, modifier = Modifier.padding(start = 8.dp, end = 4.dp))
                    }
                }
            }
        }
    }
}

/** Common screen frame: system-area spacing and room for the tab bar. */
@Composable
fun ScreenColumn(content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) {
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(start = 20.dp, end = 20.dp, top = 62.dp, bottom = 130.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
        content = content,
    )
}

fun openUrl(context: android.content.Context, url: String) {
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

fun routeLabel(kind: RouteKind): String = when (kind) {
    RouteKind.LAN -> "LAN"
    RouteKind.VPN -> "Remote"
    RouteKind.OFFLINE -> "Offline"
}

fun greeting(): String {
    val h = java.util.Calendar.getInstance().get(java.util.Calendar.HOUR_OF_DAY)
    return when {
        h < 5 -> "Good night"
        h < 12 -> "Good morning"
        h < 18 -> "Good afternoon"
        else -> "Good evening"
    }
}

fun formatBytes(bytes: Long, digits: Int = 0): String {
    val units = listOf("B", "KB", "MB", "GB", "TB")
    var v = bytes.toDouble()
    var i = 0
    while (v >= 1024 && i < units.size - 1) {
        v /= 1024
        i++
    }
    return if (i >= 3) "%.${digits}f %s".format(v, units[i]) else "%.0f %s".format(v, units[i])
}

fun formatRate(bps: Long): Pair<String, String> = when {
    bps < 1024 -> "$bps" to "B/s"
    bps < 1024 * 1024 -> "%.1f".format(bps / 1024.0) to "KB/s"
    else -> "%.1f".format(bps / 1048576.0) to "MB/s"
}

fun formatUptime(secs: Long): String {
    val d = secs / 86400
    val h = (secs % 86400) / 3600
    val m = (secs % 3600) / 60
    return when {
        d > 0 -> "${d}d ${h}h"
        h > 0 -> "${h}h ${m}m"
        else -> "${m}m"
    }
}

fun ago(epochSec: Long): String {
    val s = System.currentTimeMillis() / 1000 - epochSec
    return when {
        epochSec <= 0 -> "Never"
        s < 60 -> "Just now"
        s < 3600 -> "${s / 60} min ago"
        s < 86400 -> "${s / 3600} h ago"
        else -> "${s / 86400} d ago"
    }
}

fun primaryIp(s: TelemetrySnapshot?): String? {
    val n = s?.network ?: return null
    val iface = n.interfaces.firstOrNull { it.name == n.primary } ?: return null
    return iface.addresses.firstOrNull { it.contains('.') }?.substringBefore('/')
}

@Composable
fun rememberLaunch(): (suspend () -> Unit) -> Unit {
    val scope = rememberCoroutineScope()
    return { block -> scope.launch { block() } }
}
