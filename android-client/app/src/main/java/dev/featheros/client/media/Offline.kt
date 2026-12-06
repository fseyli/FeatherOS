package dev.featheros.client.media

import android.content.Context
import androidx.compose.runtime.mutableStateListOf
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import com.google.gson.Gson
import com.google.gson.reflect.TypeToken
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.security.TokenStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Request
import java.io.File
import java.util.concurrent.TimeUnit

/** A song or video kept on this phone to play without the server. */
data class OfflineEntry(
    val kind: String,
    val id: Long,
    val title: String,
    val subtitle: String,
    val ext: String,
    val thumb: Long?,
    val duration: Double?,
    var size: Long = 0,
    var done: Boolean = false,
    var error: String? = null,
    val addedAt: Long = System.currentTimeMillis() / 1000,
)

/** The list of downloads, kept in a small JSON file next to the files. */
object Offline {
    val entries = mutableStateListOf<OfflineEntry>()
    private var loaded = false
    private val gson = Gson()

    private fun index(ctx: Context) = File(ctx.filesDir, "offline.json")
    private fun dir(ctx: Context, kind: String) = File(ctx.getExternalFilesDir(null) ?: ctx.filesDir, "offline/$kind").apply { mkdirs() }
    fun file(ctx: Context, e: OfflineEntry) = File(dir(ctx, e.kind), "${e.id}.${e.ext}")

    @Synchronized
    fun load(ctx: Context) {
        if (loaded) return
        loaded = true
        val list: List<OfflineEntry> = runCatching {
            gson.fromJson<List<OfflineEntry>>(index(ctx).readText(), object : TypeToken<List<OfflineEntry>>() {}.type)
        }.getOrNull().orEmpty()
        entries.clear()
        entries.addAll(list)
    }

    @Synchronized
    private fun save(ctx: Context) {
        index(ctx).writeText(gson.toJson(entries.toList()))
    }

    fun find(ctx: Context, kind: String, id: Long): OfflineEntry? {
        load(ctx)
        return entries.firstOrNull { it.kind == kind && it.id == id }
    }

    /** The local file when the download finished, else null. */
    fun local(ctx: Context, kind: String, id: Long): File? = find(ctx, kind, id)?.takeIf { it.done }?.let { file(ctx, it) }?.takeIf { it.exists() }

    fun add(ctx: Context, e: OfflineEntry) {
        load(ctx)
        if (entries.any { it.kind == e.kind && it.id == e.id && (it.done || it.error == null) }) return
        entries.removeAll { it.kind == e.kind && it.id == e.id }
        entries.add(e)
        save(ctx)
        val req = OneTimeWorkRequestBuilder<DownloadWorker>()
            .setInputData(workDataOf("kind" to e.kind, "id" to e.id))
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).setRequiresStorageNotLow(true).build())
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
            .build()
        WorkManager.getInstance(ctx).enqueueUniqueWork("offline-${e.kind}-${e.id}", ExistingWorkPolicy.KEEP, req)
    }

    fun remove(ctx: Context, kind: String, id: Long) {
        load(ctx)
        WorkManager.getInstance(ctx).cancelUniqueWork("offline-$kind-$id")
        entries.filter { it.kind == kind && it.id == id }.forEach { file(ctx, it).delete() }
        entries.removeAll { it.kind == kind && it.id == id }
        save(ctx)
    }

    internal fun update(ctx: Context, kind: String, id: Long, change: (OfflineEntry) -> OfflineEntry) {
        val i = entries.indexOfFirst { it.kind == kind && it.id == id }
        if (i < 0) return
        entries[i] = change(entries[i])
        save(ctx)
    }
}

/** Downloads one original file into the app's own storage, resuming after a break. */
class DownloadWorker(ctx: Context, params: WorkerParameters) : CoroutineWorker(ctx, params) {
    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        val kind = inputData.getString("kind") ?: return@withContext Result.failure()
        val id = inputData.getLong("id", -1)
        val ctx = applicationContext
        val entry = Offline.find(ctx, kind, id) ?: return@withContext Result.success()
        val store = TokenStore(ctx)
        val token = store.loadToken() ?: return@withContext Result.failure()
        val profile = store.getProfile()
        val api = FeatherApiClient()
        val endpoint = ServerDiscovery.resolve(ctx, api, store)
        if (endpoint.routeKind == RouteKind.OFFLINE) return@withContext Result.retry()
        val target = Offline.file(ctx, entry)
        val part = File(target.path + ".part")
        val have = if (part.exists()) part.length() else 0L
        val req = Request.Builder()
            .url("${endpoint.url.trimEnd('/')}/api/v1/media/$kind/items/$id/file")
            .header("Authorization", "Bearer $token")
            .apply { if (have > 0) header("Range", "bytes=$have-") }
            .build()
        val http = FeatherApiClient.defaultHttpClient().newBuilder().readTimeout(5, TimeUnit.MINUTES).build()
        try {
            http.newCall(req).execute().use { resp ->
                if (resp.code == 404 || resp.code == 403) {
                    Offline.update(ctx, kind, id) { it.copy(error = "No longer available on the server") }
                    return@withContext Result.failure()
                }
                if (!resp.isSuccessful) return@withContext Result.retry()
                val append = resp.code == 206
                val total = (resp.body?.contentLength() ?: -1L).let { if (it > 0 && append) it + have else it }
                var done = if (append) have else 0L
                resp.body!!.byteStream().use { input ->
                    java.io.FileOutputStream(part, append).use { out ->
                        val buf = ByteArray(256 * 1024)
                        var last = 0L
                        while (true) {
                            if (isStopped) return@withContext Result.retry()
                            val n = input.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            done += n
                            if (done - last > 2_000_000) {
                                last = done
                                setProgress(workDataOf("done" to done, "total" to total))
                            }
                        }
                    }
                }
                if (total > 0 && done < total) return@withContext Result.retry()
                part.renameTo(target)
                Offline.update(ctx, kind, id) { it.copy(size = target.length(), done = true, error = null) }
            }
            Result.success()
        } catch (e: java.io.IOException) {
            if (runAttemptCount >= 8) {
                Offline.update(ctx, kind, id) { it.copy(error = e.message ?: "Download failed") }
                Result.failure()
            } else Result.retry()
        }
    }
}
