package dev.featheros.client.workers

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import dev.featheros.client.R
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.MediaApi
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.network.SyncCheckRequest
import dev.featheros.client.network.SyncFileManifest
import dev.featheros.client.security.TokenStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.sync.withLock
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.TimeUnit

/**
 * Phone photo and video backup to `/DATA/Backups/<device>/Camera/`.
 *
 * 1. Lists every photo (and video, when switched on) the phone's gallery shows,
 *    in all folders: camera, screenshots, downloads, messaging apps and so on.
 * 2. Checks indexed items against server metadata. Only restore an absent
 *    copy when the server can distinguish loss from an intentional deletion.
 * 3. Hashes the rest, asks the server which it still needs (`/sync/check`) and
 *    uploads those in resumable 8 MB pieces (`/sync/chunk`), so videos of any
 *    size go through.
 *
 * Runs on demand, every hour, and (when switched on) a few seconds after a new
 * photo or video appears.
 */
class MediaBackupWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {

    private data class LocalMedia(
        val uri: Uri,
        val key: String,
        val relPath: String,
        val size: Long,
        val mtime: Long,
        val isVideo: Boolean,
    )

    override suspend fun doWork(): Result {
        val result = runLock.withLock { backUp() }
        // A content trigger fires once; queue the next one.
        if (TAG_NEW_MEDIA in tags && result !is Result.Retry) {
            scheduleOnNewMedia(applicationContext, TokenStore(applicationContext).getFlag(FLAG_ON_NEW_MEDIA, false), replace = false)
        }
        return result
    }

    private suspend fun backUp(): Result {
        val store = TokenStore(applicationContext)
        val token = store.loadToken() ?: return Result.success()
        if (!canReadMedia(applicationContext)) return Result.success()
        val profile = store.getProfile()
        val api = FeatherApiClient()

        val endpoint = ServerDiscovery.resolve(applicationContext, api, store)
        if (endpoint.routeKind == RouteKind.OFFLINE || endpoint.url.isBlank()) {
            return Result.retry()
        }

        val index = BackupIndex(File(applicationContext.filesDir, INDEX_FILE))
        val all = scanAllMedia(store.getFlag(FLAG_VIDEOS, false))
        // On mobile data, videos can wait for Wi-Fi (setting, on by default).
        val metered = isMetered(applicationContext)
        val holdVideos = metered && store.getFlag(FLAG_VIDEOS_WIFI_ONLY, true)
        val repairs = hashSetOf<String>()
        for (batch in all.filter { it.key in index && !(holdVideos && it.isVideo) }.chunked(BATCH)) {
            val status = check(api, endpoint.url, token, profile.deviceId,
                batch.map { SyncFileManifest(it.relPath, it.size, it.mtime) }) ?: return Result.retry()
            repairs += repairCandidates(status)
        }
        val waiting = all.filter { it.key !in index || it.relPath in repairs }
        val todo = if (holdVideos) waiting.filter { !it.isVideo } else waiting
        val heldBack = waiting.size - todo.size
        if (heldBack > 0) waitForWifi(applicationContext)
        store.setText(KEY_HELD, heldBack.toString())
        val done = AtomicInteger(all.size - waiting.size)
        report(store, done.get(), all.size)
        if (todo.isEmpty()) {
            store.recordCameraSync(System.currentTimeMillis() / 1000L, 0)
            linkGallery(store, endpoint.url, token, profile.deviceName, profile.deviceId, force = false)
            return Result.success()
        }

        createChannel()
        runCatching { setForeground(foregroundInfo(done.get(), all.size)) }

        val uploaded = AtomicInteger(0)
        val failed = AtomicInteger(0)
        val gate = Semaphore(PARALLEL)
        var lastShown = 0L
        suspend fun tick() {
            val now = System.currentTimeMillis()
            if (now - lastShown < 1000) return
            lastShown = now
            report(store, done.get(), all.size)
            runCatching { setForeground(foregroundInfo(done.get(), all.size)) }
        }

        for (batch in todo.chunked(BATCH)) {
            if (isStopped) break
            // 1. Ask with name, size and time only: no file is read for this.
            val check = check(api, endpoint.url, token, profile.deviceId, batch.map { SyncFileManifest(it.relPath, it.size, it.mtime) })
                ?: run {
                    index.save()
                    return Result.retry()
                }
            val missing = check.missingOrModified.toHashSet()
            // 2. Same size on the server but another time: the fingerprint decides.
            val unsure = check.needHash.orEmpty().toHashSet()
            if (unsure.isNotEmpty()) {
                val hashed = batch.filter { it.relPath in unsure }.mapNotNull { m ->
                    runCatching { applicationContext.contentResolver.openInputStream(m.uri)?.use { FeatherApiClient.sha256Hex(it) } }
                        .getOrNull()?.let { SyncFileManifest(m.relPath, m.size, m.mtime, it) }
                }
                if (hashed.size != unsure.size) return Result.retry()
                val confirmed = check(api, endpoint.url, token, profile.deviceId, hashed) ?: return Result.retry()
                if (!confirmed.needHash.isNullOrEmpty()) return Result.retry()
                missing += confirmed.missingOrModified
            }
            if (batch.any { it.relPath in repairs && it.relPath in missing &&
                    it.relPath !in check.repairable.orEmpty() }) return Result.retry()
            val partial = check.partial.orEmpty()
            // 3. Upload what's missing, a few files at a time.
            coroutineScope {
                for (m in batch) {
                    if (m.relPath !in missing) {
                        // Already on the server.
                        index.add(m.key)
                        done.incrementAndGet()
                        continue
                    }
                    launch(Dispatchers.IO) {
                        gate.withPermit {
                            if (isStopped) return@withPermit
                            val res = api.uploadSyncStreaming(
                                baseUrl = endpoint.url,
                                token = token,
                                deviceId = profile.deviceId,
                                targetFolder = TARGET,
                                relPath = m.relPath,
                                size = m.size,
                                mtime = m.mtime,
                                start = partial[m.relPath] ?: 0L,
                                repairOnly = m.relPath in repairs,
                                open = { applicationContext.contentResolver.openInputStream(m.uri) },
                            )
                            if (res.isSuccess) {
                                index.add(m.key)
                                uploaded.incrementAndGet()
                                done.incrementAndGet()
                            } else {
                                failed.incrementAndGet()
                                android.util.Log.w(LOG, "Upload failed for ${m.relPath}: ${res.exceptionOrNull()?.message}")
                            }
                            tick()
                        }
                    }
                }
            }
            index.save()
            report(store, done.get(), all.size)
        }
        index.save()
        val uploadedCount = uploaded.get()
        val failedCount = failed.get()

        if (failedCount == 0 && !isStopped) store.recordCameraSync(System.currentTimeMillis() / 1000L, uploadedCount)
        linkGallery(store, endpoint.url, token, profile.deviceName, profile.deviceId, force = uploadedCount > 0)
        if (uploadedCount > 0) {
            val extra = buildList {
                if (failedCount > 0) add("$failedCount will be tried again")
                if (heldBack > 0) add("$heldBack video${if (heldBack == 1) "" else "s"} wait for Wi-Fi")
            }.joinToString(" · ")
            postNotification(
                "Feather backup",
                "Backed up $uploadedCount new item${if (uploadedCount == 1) "" else "s"}" + if (extra.isNotEmpty()) " · $extra" else "",
            )
        }
        return if (failedCount > 0 || isStopped) Result.retry() else Result.success()
    }

    private suspend fun check(api: FeatherApiClient, url: String, token: String, deviceId: String, files: List<SyncFileManifest>) =
        if (files.isEmpty()) {
            dev.featheros.client.network.SyncCheckResponse()
        } else {
            api.checkSyncDelta(url, token, SyncCheckRequest(deviceId = deviceId, targetFolder = TARGET, files = files))
                .onFailure { android.util.Log.w(LOG, "Check failed: ${it.message}") }
                .getOrNull()?.takeIf { it.checkedCount == files.size &&
                    it.upToDateCount + it.needHash.orEmpty().size + it.missingOrModified.size == files.size }
        }

    /** The backup folder doubles as a Gallery library, so the photos show in Photos everywhere. */
    private suspend fun linkGallery(store: TokenStore, url: String, token: String, deviceName: String, deviceId: String, force: Boolean) {
        if (!force && store.getFlag(FLAG_GALLERY_LINKED, false)) return
        runCatching {
            MediaApi().ensureGalleryLibrary(url, token, "$deviceName camera", "/Backups/$deviceId/$TARGET")
        }.onSuccess { store.setFlag(FLAG_GALLERY_LINKED, true) }
            .onFailure { android.util.Log.w(LOG, "Could not add the camera folder to Gallery: ${it.message}") }
    }

    private suspend fun report(store: TokenStore, done: Int, total: Int) {
        store.setText(KEY_DONE, done.toString())
        store.setText(KEY_TOTAL, total.toString())
        setProgress(workDataOf(PROGRESS_DONE to done, PROGRESS_TOTAL to total))
    }

    /** Every photo (and video) the phone's gallery shows, newest first. */
    private fun scanAllMedia(includeVideos: Boolean): List<LocalMedia> {
        val out = mutableListOf<LocalMedia>()
        val original = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
            ContextCompat.checkSelfPermission(applicationContext, Manifest.permission.ACCESS_MEDIA_LOCATION) == PackageManager.PERMISSION_GRANTED
        val collections = listOfNotNull(
            "i" to MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
            if (includeVideos) "v" to MediaStore.Video.Media.EXTERNAL_CONTENT_URI else null,
        )
        val hasRelPath = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
        val projection = arrayOf(
            MediaStore.MediaColumns._ID,
            MediaStore.MediaColumns.DISPLAY_NAME,
            MediaStore.MediaColumns.SIZE,
            MediaStore.MediaColumns.DATE_MODIFIED,
            if (hasRelPath) MediaStore.MediaColumns.RELATIVE_PATH else MediaStore.Images.ImageColumns.BUCKET_DISPLAY_NAME,
        )
        for ((kind, collection) in collections) {
            val cursor = runCatching {
                applicationContext.contentResolver.query(collection, projection, null, null, "${MediaStore.MediaColumns.DATE_MODIFIED} DESC")
            }.getOrNull() ?: continue
            cursor.use { c ->
                while (c.moveToNext()) {
                    val id = c.getLong(0)
                    val name = c.getString(1)?.takeIf { it.isNotBlank() } ?: continue
                    val size = c.getLong(2)
                    if (size <= 0L) continue
                    val mtime = c.getLong(3)
                    val folder = c.getString(4)?.replace('\\', '/')?.trim('/')?.takeIf { it.isNotBlank() } ?: "Camera"
                    var uri = ContentUris.withAppendedId(collection, id)
                    // Keep the photo's location in the backup copy.
                    if (original && kind == "i") uri = MediaStore.setRequireOriginal(uri)
                    out += LocalMedia(uri, "$kind:$id:$size:$mtime", "$folder/$name", size, mtime, kind == "v")
                }
            }
        }
        out.sortByDescending { it.mtime }
        return out
    }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = applicationContext.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
            nm.createNotificationChannel(NotificationChannel(CHANNEL_ID, "Feather Sync", NotificationManager.IMPORTANCE_LOW))
        }
    }

    private fun foregroundInfo(done: Int, total: Int): ForegroundInfo {
        val notif = NotificationCompat.Builder(applicationContext, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_feather)
            .setContentTitle("Backing up photos")
            .setContentText("$done of $total")
            .setProgress(total.coerceAtLeast(1), done, false)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .build()
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ForegroundInfo(PROGRESS_NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            ForegroundInfo(PROGRESS_NOTIF_ID, notif)
        }
    }

    private fun postNotification(title: String, body: String) {
        val nm = applicationContext.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        createChannel()
        val notif = NotificationCompat.Builder(applicationContext, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_feather)
            .setContentTitle(title)
            .setContentText(body)
            .setAutoCancel(true)
            .build()
        runCatching { nm.notify(NOTIF_ID, notif) }
    }

    /** Items this phone has already backed up, one key per line. */
    private class BackupIndex(private val file: File) {
        private val keys: MutableSet<String> = runCatching { file.readLines().filter { it.isNotBlank() }.toHashSet() }.getOrDefault(hashSetOf())
        private var dirty = false
        @Synchronized operator fun contains(key: String) = key in keys
        @Synchronized fun add(key: String) { if (keys.add(key)) dirty = true }
        @Synchronized fun save() {
            if (!dirty) return
            runCatching {
                val tmp = File(file.parentFile, file.name + ".tmp")
                tmp.writeText(keys.joinToString("\n"))
                tmp.renameTo(file)
            }
            dirty = false
        }
    }

    companion object {
        private const val LOG = "FeatherBackup"
        private const val PERIODIC_WORK_NAME = "feather_camera_auto_backup"
        const val ONE_TIME_WORK_NAME = "feather_camera_sync_now"
        private const val NEW_MEDIA_WORK_NAME = "feather_camera_new_media"
        /** Every backup run carries this tag, so the screen can follow any of them. */
        const val TAG_BACKUP = "feather_backup"
        private const val TAG_NEW_MEDIA = "feather_backup_new_media"
        private const val CHANNEL_ID = "feather_sync_channel"
        private const val NOTIF_ID = 4102
        private const val PROGRESS_NOTIF_ID = 4103
        private const val TARGET = "Camera"
        private const val INDEX_FILE = "backup-index.txt"
        private const val BATCH = 100
        /** Files uploading at the same time. */
        private const val PARALLEL = 4
        private const val WIFI_WAIT_WORK_NAME = "feather_camera_wifi_wait"
        const val PROGRESS_DONE = "done"
        const val PROGRESS_TOTAL = "total"
        /** Photo backup settings (stored in TokenStore flags). */
        const val FLAG_WIFI_ONLY = "photos_wifi_only"
        const val FLAG_GALLERY_LINKED = "photos_gallery_linked"
        const val FLAG_VIDEOS = "photos_include_videos"
        const val FLAG_ON_NEW_MEDIA = "photos_on_new_media"
        /** With mobile data allowed, leave videos for Wi-Fi (on by default). */
        const val FLAG_VIDEOS_WIFI_ONLY = "photos_videos_wifi_only"
        /** Last known counts: backed up / everything on the phone. */
        const val KEY_DONE = "backup_done"
        const val KEY_TOTAL = "backup_total"
        /** Videos left for Wi-Fi on the last run. */
        const val KEY_HELD = "backup_held_videos"

        /** One run at a time, whichever started it. */
        private val runLock = Mutex()

        fun canReadMedia(context: Context): Boolean {
            val perm = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES else Manifest.permission.READ_EXTERNAL_STORAGE
            return ContextCompat.checkSelfPermission(context, perm) == PackageManager.PERMISSION_GRANTED ||
                (Build.VERSION.SDK_INT >= 34 && ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) == PackageManager.PERMISSION_GRANTED)
        }

        /** True when Android only lets Feather see the photos the user picked. */
        fun isLimitedAccess(context: Context): Boolean =
            Build.VERSION.SDK_INT >= 34 &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_IMAGES) != PackageManager.PERMISSION_GRANTED &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) == PackageManager.PERMISSION_GRANTED

        /** True on mobile data (or any connection Android counts as metered). */
        fun isMetered(context: Context): Boolean =
            (context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager)?.isActiveNetworkMetered ?: false

        /** One more run as soon as the phone is on Wi-Fi, for videos held back on mobile data. */
        fun waitForWifi(context: Context) {
            val req = OneTimeWorkRequestBuilder<MediaBackupWorker>()
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.UNMETERED).build())
                .addTag(TAG_BACKUP)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(WIFI_WAIT_WORK_NAME, ExistingWorkPolicy.KEEP, req)
        }

        /** Forget what was backed up, so the next run checks every item with the server again. */
        fun forgetIndex(context: Context) {
            File(context.filesDir, INDEX_FILE).delete()
        }

        private fun networkConstraints(context: Context, wifiOnlyAllowed: Boolean): Constraints {
            val wifiOnly = wifiOnlyAllowed && TokenStore(context).getFlag(FLAG_WIFI_ONLY, true)
            return Constraints.Builder()
                .setRequiredNetworkType(if (wifiOnly) NetworkType.UNMETERED else NetworkType.CONNECTED)
                .setRequiresBatteryNotLow(true)
                .build()
        }

        fun schedulePeriodic(context: Context, enabled: Boolean) {
            val wm = WorkManager.getInstance(context)
            if (!enabled) {
                wm.cancelUniqueWork(PERIODIC_WORK_NAME)
                return
            }
            val req = PeriodicWorkRequestBuilder<MediaBackupWorker>(1, TimeUnit.HOURS)
                .setConstraints(networkConstraints(context, true))
                .addTag(TAG_BACKUP)
                .build()
            wm.enqueueUniquePeriodicWork(PERIODIC_WORK_NAME, ExistingPeriodicWorkPolicy.UPDATE, req)
        }

        /**
         * Back up a few seconds after a new photo (or video) lands in the
         * phone's gallery. [replace] = false keeps a waiting trigger as it is.
         */
        fun scheduleOnNewMedia(context: Context, enabled: Boolean, replace: Boolean = true) {
            val wm = WorkManager.getInstance(context)
            if (!enabled) {
                wm.cancelUniqueWork(NEW_MEDIA_WORK_NAME)
                return
            }
            val base = networkConstraints(context, true)
            val builder = Constraints.Builder()
                .setRequiredNetworkType(base.requiredNetworkType)
                .setRequiresBatteryNotLow(true)
                .addContentUriTrigger(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true)
                .setTriggerContentUpdateDelay(5, TimeUnit.SECONDS)
                .setTriggerContentMaxDelay(1, TimeUnit.MINUTES)
            if (TokenStore(context).getFlag(FLAG_VIDEOS, false)) {
                builder.addContentUriTrigger(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, true)
            }
            val req = OneTimeWorkRequestBuilder<MediaBackupWorker>()
                .setConstraints(builder.build())
                .addTag(TAG_BACKUP)
                .addTag(TAG_NEW_MEDIA)
                .build()
            wm.enqueueUniqueWork(
                NEW_MEDIA_WORK_NAME,
                if (replace) ExistingWorkPolicy.REPLACE else ExistingWorkPolicy.APPEND_OR_REPLACE,
                req,
            )
        }

        /** Re-arms the background backups after the app starts (settings kept in the store). */
        fun restore(context: Context) {
            val store = TokenStore(context)
            if (!store.isPaired()) return
            if (store.getProfile().autoCameraBackup) schedulePeriodic(context, true)
            if (store.getFlag(FLAG_ON_NEW_MEDIA, false)) {
                val wm = WorkManager.getInstance(context)
                val waiting = runCatching {
                    wm.getWorkInfosForUniqueWork(NEW_MEDIA_WORK_NAME).get().any { !it.state.isFinished }
                }.getOrDefault(false)
                if (!waiting) scheduleOnNewMedia(context, true)
            }
        }

        fun triggerImmediate(context: Context) {
            val constraints = Constraints.Builder()
                .setRequiredNetworkType(NetworkType.CONNECTED)
                .build()
            val req = OneTimeWorkRequestBuilder<MediaBackupWorker>()
                .setConstraints(constraints)
                .addTag(TAG_BACKUP)
                .build()
            WorkManager.getInstance(context)
                .enqueueUniqueWork(ONE_TIME_WORK_NAME, ExistingWorkPolicy.KEEP, req)
        }
    }
}

internal fun repairCandidates(status: dev.featheros.client.network.SyncCheckResponse): Set<String> =
    status.repairable.orEmpty().intersect(status.missingOrModified.toSet())
