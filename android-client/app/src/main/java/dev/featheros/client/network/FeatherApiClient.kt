package dev.featheros.client.network

import com.google.gson.Gson
import com.google.gson.reflect.TypeToken
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.io.InputStream
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

/**
 * Feather OS REST + WebSocket API Client.
 * Authenticates via revocable `Authorization: Bearer fth_...` device tokens.
 */
class FeatherApiClient(
    private val http: OkHttpClient = defaultHttpClient(),
    private val gson: Gson = Gson(),
) {
    private val probeHttp: OkHttpClient = http.newBuilder()
        .connectTimeout(1200, TimeUnit.MILLISECONDS)
        .readTimeout(1200, TimeUnit.MILLISECONDS)
        .build()

    suspend fun probeHealth(baseUrl: String): HealthResponse? = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/health")
                .get()
                .build()
            probeHttp.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return@use null
                val body = resp.body?.string() ?: return@use null
                val parsed = gson.fromJson(body, HealthResponse::class.java)
                if (parsed.status == "ok") parsed else null
            }
        }.getOrNull()
    }

    suspend fun pairDevice(
        baseUrl: String,
        requestBody: DeviceTokenRequest,
    ): Result<DeviceTokenResponse> = withContext(Dispatchers.IO) {
        runCatching {
            val json = gson.toJson(requestBody)
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/auth/device-token")
                .post(json.toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                val text = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    error("Pairing failed (${resp.code}): $text")
                }
                gson.fromJson(text, DeviceTokenResponse::class.java)
            }
        }
    }

    suspend fun fetchSnapshot(baseUrl: String, token: String): Result<TelemetrySnapshot> =
        getJson(baseUrl, "/api/v1/telemetry/snapshot", token, TelemetrySnapshot::class.java)

    suspend fun fetchTrustSummary(baseUrl: String, token: String): Result<TrustSummaryResponse> =
        getJson(baseUrl, "/api/v1/trust/summary", token, TrustSummaryResponse::class.java)

    suspend fun fetchZfsOverview(baseUrl: String, token: String): Result<ZfsOverview> =
        getJson(baseUrl, "/api/v1/storage/zfs", token, ZfsOverview::class.java)

    suspend fun fetchContainers(baseUrl: String, token: String): Result<List<ContainerInfo>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val req = Request.Builder()
                    .url("${baseUrl.trimEnd('/')}/api/v1/docker/containers")
                    .header("Authorization", "Bearer $token")
                    .get()
                    .build()
                http.newCall(req).execute().use { resp ->
                    val text = resp.body?.string().orEmpty()
                    if (!resp.isSuccessful) error("Containers HTTP ${resp.code}: $text")
                    val listType = object : TypeToken<List<ContainerInfo>>() {}.type
                    gson.fromJson<List<ContainerInfo>>(text, listType) ?: emptyList()
                }
            }
        }

    suspend fun containerAction(
        baseUrl: String,
        token: String,
        containerId: String,
        action: String,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/docker/containers/$containerId/$action")
                .header("Authorization", "Bearer $token")
                .post("{}".toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) {
                    error("Container $action failed (HTTP ${resp.code})")
                }
            }
        }
    }

    /** Stream live telemetry samples over `/api/v1/telemetry/ws`. */
    fun streamTelemetry(baseUrl: String, token: String): Flow<TelemetrySnapshot> = callbackFlow {
        val wsUrl = baseUrl.trimEnd('/')
            .replaceFirst("https://", "wss://")
            .replaceFirst("http://", "ws://") + "/api/v1/telemetry/ws"

        val req = Request.Builder()
            .url(wsUrl)
            .header("Authorization", "Bearer $token")
            .build()

        val ws = http.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onMessage(webSocket: WebSocket, text: String) {
                    runCatching {
                        gson.fromJson(text, TelemetrySnapshot::class.java)
                    }.onSuccess { trySend(it) }
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    close(t)
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    close()
                }
            },
        )
        awaitClose { ws.close(1000, "closed") }
    }

    suspend fun checkSyncDelta(
        baseUrl: String,
        token: String,
        body: SyncCheckRequest,
    ): Result<SyncCheckResponse> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/sync/check")
                .header("Authorization", "Bearer $token")
                .post(gson.toJson(body).toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                val text = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) error("Sync check failed (${resp.code}): $text")
                gson.fromJson(text, SyncCheckResponse::class.java)
            }
        }
    }

    suspend fun uploadSyncFile(
        baseUrl: String,
        token: String,
        deviceId: String,
        targetFolder: String,
        relPath: String,
        sha256: String,
        bytes: ByteArray,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/sync/upload")
                .header("Authorization", "Bearer $token")
                .header("X-Device-Id", deviceId)
                .header("X-Target-Folder", targetFolder)
                .header("X-Rel-Path", relPath)
                .header("X-Sha256", sha256)
                .post(bytes.toRequestBody(OCTET_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) {
                    error("Sync upload failed (${resp.code}): ${resp.body?.string().orEmpty()}")
                }
            }
        }
    }

    /**
     * Uploads a backup file of any size in pieces, reading it only once: the
     * SHA-256 is worked out while the pieces go out and sent with the last
     * one, and the server checks the whole file against it before keeping it.
     * [start] resumes a file the server already holds part of (those bytes are
     * read again on the phone only to finish the SHA-256, not sent again).
     */
    suspend fun uploadSyncStreaming(
        baseUrl: String,
        token: String,
        deviceId: String,
        targetFolder: String,
        relPath: String,
        size: Long,
        mtime: Long,
        start: Long,
        repairOnly: Boolean = false,
        open: () -> InputStream?,
        onBytes: (Long) -> Unit = {},
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val enc = { s: String -> java.net.URLEncoder.encode(s, "UTF-8") }
            val base = "${baseUrl.trimEnd('/')}/api/v1/sync/chunk?deviceId=${enc(deviceId)}&targetFolder=${enc(targetFolder)}&relPath=${enc(relPath)}&repairOnly=$repairOnly"
            var from = if (start in 1 until size) start else 0L
            var restarted = false
            while (true) {
                val code = sendStreaming(base, token, size, mtime, from, open, onBytes) ?: return@runCatching
                // 409: the server holds a different amount; start over once.
                if (code == 409 && !restarted) {
                    restarted = true
                    from = 0L
                    continue
                }
                error("Backup upload failed (HTTP $code)")
            }
        }
    }

    /** Sends the file from [start]; null when done, else the failing HTTP code. */
    private fun sendStreaming(
        base: String,
        token: String,
        size: Long,
        mtime: Long,
        start: Long,
        open: () -> InputStream?,
        onBytes: (Long) -> Unit,
    ): Int? {
        val digest = MessageDigest.getInstance("SHA-256")
        val stream = open() ?: error("The file could not be opened")
        stream.use { input ->
            val buf = ByteArray(CHUNK_BYTES)
            // Bytes the server already has: only fed into the SHA-256.
            var skipped = 0L
            while (skipped < start) {
                val n = input.read(buf, 0, minOf(buf.size.toLong(), start - skipped).toInt())
                if (n < 0) error("The file got shorter while backing up")
                digest.update(buf, 0, n)
                skipped += n
            }
            var offset = start
            while (offset < size) {
                val want = minOf(buf.size.toLong(), size - offset).toInt()
                var filled = 0
                while (filled < want) {
                    val n = input.read(buf, filled, want - filled)
                    if (n < 0) break
                    filled += n
                }
                if (filled < want) error("The file got shorter while backing up")
                digest.update(buf, 0, filled)
                val last = offset + filled >= size
                if (last && input.read() != -1) error("Source grew during backup")
                val hash = if (last) digest.digest().joinToString("") { "%02x".format(it) } else ""
                val sha = if (last) "&sha256=$hash" else ""
                val req = Request.Builder()
                    .url("$base&offset=$offset&total=$size&mtime=$mtime$sha")
                    .header("Authorization", "Bearer $token")
                    .put(buf.toRequestBody(OCTET_MEDIA, 0, filled))
                    .build()
                http.newCall(req).execute().use { response ->
                    if (!response.isSuccessful) return response.code
                    val receipt = gson.fromJson(response.body?.string(), com.google.gson.JsonObject::class.java)
                    check(receipt["received"].asLong == offset + filled && receipt["done"].asBoolean == last)
                    if (last) check(receipt["sha256"].asString == hash)
                }
                offset += filled
                onBytes(offset)
            }
        }
        return null
    }

    suspend fun uploadToInbox(
        baseUrl: String,
        token: String,
        filename: String,
        bytes: ByteArray,
    ): Result<InboxUploadResponse> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/sync/inbox")
                .header("Authorization", "Bearer $token")
                .header("X-Filename", filename)
                .post(bytes.toRequestBody(OCTET_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                val text = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) error("Inbox upload failed (${resp.code}): $text")
                gson.fromJson(text, InboxUploadResponse::class.java)
            }
        }
    }

    // ---- PeerDrop -------------------------------------------------------

    suspend fun peerDevices(baseUrl: String, token: String): Result<List<PeerDevice>> =
        getJson(baseUrl, "/api/v1/peerdrop/devices", token, PeerDevicesResponse::class.java).map { it.devices }

    suspend fun peerInbox(baseUrl: String, token: String): Result<List<PeerTransfer>> =
        getList(baseUrl, "/api/v1/peerdrop/inbox", token, object : TypeToken<List<PeerTransfer>>() {})

    suspend fun peerRecent(baseUrl: String, token: String): Result<List<PeerTransfer>> =
        getList(baseUrl, "/api/v1/peerdrop/recent", token, object : TypeToken<List<PeerTransfer>>() {})

    /** Send a file to another device (`to` = device id) or to `server` (/DATA/Inbox). */
    suspend fun peerSend(baseUrl: String, token: String, to: String, fileName: String, bytes: ByteArray): Result<Unit> =
        withContext(Dispatchers.IO) {
            runCatching {
                val req = Request.Builder()
                    .url("${baseUrl.trimEnd('/')}/api/v1/peerdrop/send?to=$to")
                    .header("Authorization", "Bearer $token")
                    .header("X-Filename", encodeName(fileName))
                    .post(bytes.toRequestBody(OCTET_MEDIA))
                    .build()
                http.newCall(req).execute().use { resp ->
                    if (!resp.isSuccessful) error("Sending failed (${resp.code}): ${resp.body?.string().orEmpty()}")
                }
            }
        }

    /** Download a PeerDrop file sent to this phone: returns its name and bytes. */
    suspend fun peerDownload(baseUrl: String, token: String, id: Long): Result<Pair<String, ByteArray>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val req = Request.Builder()
                    .url("${baseUrl.trimEnd('/')}/api/v1/peerdrop/files/$id")
                    .header("Authorization", "Bearer $token")
                    .get()
                    .build()
                http.newCall(req).execute().use { resp ->
                    if (!resp.isSuccessful) error("Download failed (${resp.code})")
                    val name = resp.header("x-filename")?.let { decodeName(it) } ?: "file"
                    name to (resp.body?.bytes() ?: ByteArray(0))
                }
            }
        }

    suspend fun peerAck(baseUrl: String, token: String, id: Long): Result<Unit> = postEmpty(baseUrl, "/api/v1/peerdrop/files/$id/ack", token)

    // ---- Files & system ---------------------------------------------------

    suspend fun listFiles(baseUrl: String, token: String, path: String): Result<FileListing> =
        getJson(baseUrl, "/api/v1/files/list?path=" + java.net.URLEncoder.encode(path, "UTF-8"), token, FileListing::class.java)

    fun fileUrl(baseUrl: String, path: String): String =
        "${baseUrl.trimEnd('/')}/api/v1/files/download?inline=true&path=" + java.net.URLEncoder.encode(path, "UTF-8")

    suspend fun downloadBytes(url: String, token: String): Result<ByteArray> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder().url(url).header("Authorization", "Bearer $token").get().build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) error("HTTP ${resp.code}")
                resp.body?.bytes() ?: ByteArray(0)
            }
        }
    }

    /** `reboot` or `shutdown` — needs an administrator device key. */
    suspend fun power(baseUrl: String, token: String, action: String): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}/api/v1/system/power")
                .header("Authorization", "Bearer $token")
                .post(gson.toJson(mapOf("action" to action)).toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) error("Power action failed (${resp.code}): ${resp.body?.string().orEmpty()}")
            }
        }
    }

    private suspend fun postEmpty(baseUrl: String, path: String, token: String): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}$path")
                .header("Authorization", "Bearer $token")
                .post("{}".toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp -> if (!resp.isSuccessful) error("HTTP ${resp.code}") }
        }
    }

    private suspend fun <T> getList(baseUrl: String, path: String, token: String, type: TypeToken<List<T>>): Result<List<T>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val req = Request.Builder()
                    .url("${baseUrl.trimEnd('/')}$path")
                    .header("Authorization", "Bearer $token")
                    .get()
                    .build()
                http.newCall(req).execute().use { resp ->
                    val text = resp.body?.string().orEmpty()
                    if (!resp.isSuccessful) error("HTTP ${resp.code}: $text")
                    gson.fromJson<List<T>>(text, type.type) ?: emptyList()
                }
            }
        }

    private suspend fun <T> getJson(
        baseUrl: String,
        path: String,
        token: String,
        clazz: Class<T>,
    ): Result<T> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${baseUrl.trimEnd('/')}$path")
                .header("Authorization", "Bearer $token")
                .get()
                .build()
            http.newCall(req).execute().use { resp ->
                val text = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) error("HTTP ${resp.code}: $text")
                gson.fromJson(text, clazz)
            }
        }
    }

    companion object {
        private val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()
        private val OCTET_MEDIA = "application/octet-stream".toMediaType()
        private const val CHUNK_BYTES = 16 * 1024 * 1024

        fun defaultHttpClient(): OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(60, TimeUnit.SECONDS)
            .writeTimeout(120, TimeUnit.SECONDS)
            .build()

        fun sha256Hex(stream: InputStream): String {
            val digest = MessageDigest.getInstance("SHA-256")
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = stream.read(buf)
                if (n <= 0) break
                digest.update(buf, 0, n)
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }

        fun encodeName(name: String): String =
            name.toByteArray(Charsets.UTF_8).joinToString("") { b ->
                val c = b.toInt() and 0xff
                if ((c in 0x30..0x39) || (c in 0x41..0x5a) || (c in 0x61..0x7a) || c == 0x2d || c == 0x5f || c == 0x2e) c.toChar().toString()
                else "%%%02X".format(c)
            }

        fun decodeName(s: String): String {
            val out = java.io.ByteArrayOutputStream()
            var i = 0
            while (i < s.length) {
                val ch = s[i]
                if (ch == '%' && i + 2 < s.length) {
                    val v = s.substring(i + 1, i + 3).toIntOrNull(16)
                    if (v != null) {
                        out.write(v)
                        i += 3
                        continue
                    }
                }
                out.write(ch.toString().toByteArray(Charsets.UTF_8))
                i++
            }
            return out.toString("UTF-8")
        }

        fun sha256Hex(bytes: ByteArray): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
            return digest.joinToString("") { "%02x".format(it) }
        }
    }
}
