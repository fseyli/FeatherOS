package dev.featheros.client.workers

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.ContentValues
import android.content.Context
import dev.featheros.client.R
import android.content.pm.PackageManager
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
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
import java.io.File
import java.util.concurrent.TimeUnit

/** A PeerDrop file saved on this phone. */
data class SavedFile(val name: String, val from: String, val location: String, val size: Long)

/**
 * PeerDrop receiver: downloads files other devices sent to this phone through
 * the Feather server and saves them in Downloads/Feather PeerDrop.
 */
object PeerDropReceiver {
    const val FOLDER = "Feather PeerDrop"

    /** Download and save everything waiting; returns what was saved. */
    suspend fun receiveAll(context: Context, api: FeatherApiClient = FeatherApiClient()): List<SavedFile> {
        val store = TokenStore(context)
        val token = store.loadToken() ?: return emptyList()
        val profile = store.getProfile()
        val ep = ServerDiscovery.resolve(context, api, store)
        if (ep.routeKind == RouteKind.OFFLINE || ep.url.isBlank()) return emptyList()
        val pending = api.peerInbox(ep.url, token).getOrElse { return emptyList() }
        val saved = mutableListOf<SavedFile>()
        for (t in pending) {
            val (name, bytes) = api.peerDownload(ep.url, token, t.id).getOrNull() ?: continue
            val location = runCatching { save(context, name, bytes) }.getOrNull() ?: continue
            api.peerAck(ep.url, token, t.id)
            saved += SavedFile(name, t.fromName, location, t.size)
        }
        return saved
    }

    /** Writes into the public Downloads folder (Android 10+) or the app's own Downloads folder. */
    fun save(context: Context, name: String, bytes: ByteArray): String {
        val safe = name.replace(Regex("""[\\/:*?"<>|\u0000-\u001f]"""), "").ifBlank { "file" }
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, safe)
                put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/$FOLDER")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val resolver = context.contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: error("cannot create file")
            resolver.openOutputStream(uri)?.use { it.write(bytes) } ?: error("cannot write file")
            values.clear()
            values.put(MediaStore.Downloads.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
            "Downloads/$FOLDER/$safe"
        } else {
            val dir = File(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), FOLDER).apply { mkdirs() }
            var file = File(dir, safe)
            var n = 1
            while (file.exists()) {
                file = File(dir, "${safe.substringBeforeLast('.')} ($n)${if (safe.contains('.')) "." + safe.substringAfterLast('.') else ""}")
                n++
            }
            file.writeBytes(bytes)
            file.absolutePath
        }
    }

    fun notify(context: Context, files: List<SavedFile>) {
        if (files.isEmpty()) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return
        val nm = context.getSystemService(NotificationManager::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            nm.createNotificationChannel(NotificationChannel(CHANNEL, "PeerDrop", NotificationManager.IMPORTANCE_DEFAULT))
        }
        val title = if (files.size == 1) "Received ${files[0].name}" else "Received ${files.size} files"
        val body = "From ${files.first().from} · saved in Downloads/$FOLDER"
        val n = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_feather)
            .setContentTitle(title)
            .setContentText(body)
            .setAutoCancel(true)
            .build()
        NotificationManagerCompat.from(context).notify(4210, n)
    }

    private const val CHANNEL = "peerdrop"
}

/** Checks for PeerDrop files every 15 minutes in the background. */
class PeerDropWorker(appContext: Context, params: WorkerParameters) : CoroutineWorker(appContext, params) {
    override suspend fun doWork(): Result {
        val saved = PeerDropReceiver.receiveAll(applicationContext)
        PeerDropReceiver.notify(applicationContext, saved)
        runCatching { dev.featheros.client.widget.StatusWidget.refresh(applicationContext) }
        return Result.success()
    }

    companion object {
        private const val NAME = "feather_peerdrop_receive"

        fun schedule(context: Context) {
            val req = PeriodicWorkRequestBuilder<PeerDropWorker>(15, TimeUnit.MINUTES)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(NAME, ExistingPeriodicWorkPolicy.KEEP, req)
        }
    }
}
