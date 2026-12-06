package dev.featheros.client.workers

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.v3.reportPresence
import java.util.concurrent.TimeUnit

/**
 * Every ~15 minutes (Android's shortest background interval): is the phone
 * on the home network? The server runs "arrived home / left home" Flow rules
 * when the answer changes. Only home/away is sent — no location.
 */
class PresenceWorker(appContext: Context, params: WorkerParameters) : CoroutineWorker(appContext, params) {
    override suspend fun doWork(): Result {
        val store = TokenStore(applicationContext)
        if (store.loadToken() == null) return Result.success()
        val ep = ServerDiscovery.resolve(applicationContext, FeatherApiClient(), store)
        if (ep.routeKind == RouteKind.OFFLINE || ep.url.isBlank()) return Result.success()
        reportPresence(applicationContext, store, ep.url, ep.routeKind == RouteKind.LAN)
        return Result.success()
    }

    companion object {
        fun schedule(context: Context) {
            val req = PeriodicWorkRequestBuilder<PresenceWorker>(15, TimeUnit.MINUTES)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork("feather_presence", ExistingPeriodicWorkPolicy.KEEP, req)
        }
    }
}
