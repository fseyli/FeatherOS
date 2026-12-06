package dev.featheros.client.ui.v3

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.gson.Gson
import com.google.gson.JsonObject
import dev.featheros.client.media.Offline
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.workers.MediaBackupWorker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.lifecycle.repeatOnLifecycle
import dev.featheros.client.ui.v3.media.MediaConn
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.File

/** Phone and PC working together: lost-phone wipe, shared clipboard, handoff. */
object Together {
    private val http by lazy { FeatherApiClient.defaultHttpClient() }
    private val gson = Gson()
    private val JSON = "application/json".toMediaType()

    private suspend fun call(base: String, token: String, method: String, path: String, body: Any? = null): Pair<Int, String> = withContext(Dispatchers.IO) {
        runCatching {
            val b = Request.Builder().url("${base.trimEnd('/')}/api/v1$path").header("Authorization", "Bearer $token")
            when (method) {
                "GET" -> b.get()
                "DELETE" -> b.delete()
                else -> b.method(method, gson.toJson(body ?: emptyMap<String, Any>()).toRequestBody(JSON))
            }
            http.newCall(b.build()).execute().use { it.code to (it.body?.string().orEmpty()) }
        }.getOrElse { 0 to "" }
    }

    /**
     * True when this phone was marked lost in Feather: then Feather's own data
     * on it (downloaded music and movies, caches, backup list, sign-in) is
     * cleared, the server is told, and the app signs out.
     */
    suspend fun wipeIfLost(context: Context, store: TokenStore, base: String): Boolean {
        val token = store.loadToken() ?: return false
        val (code, body) = call(base, token, "GET", "/device/status")
        if (code != 200 || !runCatching { gson.fromJson(body, JsonObject::class.java)["lost"].asBoolean }.getOrDefault(false)) return false
        withContext(Dispatchers.IO) {
            Offline.load(context)
            File(context.getExternalFilesDir(null) ?: context.filesDir, "offline").deleteRecursively()
            File(context.filesDir, "offline.json").delete()
            MediaBackupWorker.forgetIndex(context)
            context.cacheDir.deleteRecursively()
        }
        call(base, token, "POST", "/device/wiped")
        store.clearToken()
        store.setText("signin_notice", "This phone was marked as lost, so Feather cleared its data and signed out.")
        return true
    }

    data class Clip(val id: Long, val from: String, val kind: String, val content: String, val createdAt: Long)
    data class ClipList(val enabled: Boolean, val me: String, val items: List<Clip>)

    suspend fun clips(base: String, token: String): ClipList? {
        val (code, body) = call(base, token, "GET", "/clipboard")
        return if (code == 200) runCatching { gson.fromJson(body, ClipList::class.java) }.getOrNull() else null
    }

    suspend fun sendClip(base: String, token: String, text: String): Boolean =
        call(base, token, "POST", "/clipboard", mapOf("kind" to if (Regex("^https?://\\S+$").matches(text.trim())) "link" else "text", "content" to text)).first == 200

    data class Handoff(val from: String, val kind: String, val payload: JsonObject, val createdAt: Long)

    suspend fun handoff(base: String, token: String): Handoff? {
        val (code, body) = call(base, token, "GET", "/handoff")
        return if (code == 200 && body.trim() != "null") runCatching { gson.fromJson(body, Handoff::class.java) }.getOrNull() else null
    }

    suspend fun putHandoff(base: String, token: String, kind: String, payload: Map<String, Any?>) =
        call(base, token, "PUT", "/handoff", mapOf("kind" to kind, "payload" to payload)).first == 200

    suspend fun takeHandoff(base: String, token: String) = call(base, token, "DELETE", "/handoff")
}

/** Home card: what your other devices copied, and "send my clipboard". */
@Composable
fun ClipboardCard(store: TokenStore, state: ServerState) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var list by remember { mutableStateOf<Together.ClipList?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(state.endpoint.url) {
        while (true) {
            val token = store.loadToken()
            if (token != null && state.online) list = Together.clips(state.endpoint.url, token)
            delay(6_000)
        }
    }
    val l = list ?: return
    if (!l.enabled) return
    val latest = l.items.firstOrNull { it.from != l.me && it.kind != "image" }
    Card(Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                LineIcon("copy", size = 18.dp)
                T("Shared clipboard", size = 16.sp, weight = FontWeight.SemiBold, modifier = Modifier.padding(start = 8.dp).weight(1f))
            }
            if (latest != null) {
                T("From ${latest.from}", size = 12.5.sp, color = C.Muted)
                T(latest.content, size = 14.sp, maxLines = 3)
            } else {
                T("Nothing from your other devices in the last 10 minutes.", size = 13.sp, color = C.Muted)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (latest != null) PillButton("Copy", small = true, icon = "copy") {
                    (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("Feather", latest.content))
                    note = "Copied"
                }
                PillButton("Send what I copied", small = true, icon = "send") {
                    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    val text = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()
                    val token = store.loadToken()
                    if (text.isNullOrBlank() || token == null) {
                        note = "Your clipboard is empty"
                    } else scope.launch {
                        note = if (Together.sendClip(state.endpoint.url, token, text)) "Sent to your other devices" else "Couldn't send it"
                    }
                }
            }
            note?.let { T(it, size = 12.5.sp, color = C.Muted) }
        }
    }
}

/** "Continue <song> from <device>" when another device handed music off. */
@Composable
fun HandoffBanner(store: TokenStore, state: ServerState, media: MediaConn) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var offer by remember { mutableStateOf<Together.Handoff?>(null) }
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(androidx.lifecycle.Lifecycle.State.RESUMED) {
            while (true) {
                val token = store.loadToken()
                if (token != null && state.online) offer = Together.handoff(state.endpoint.url, token)?.takeIf { it.kind == "music" }
                delay(8_000)
            }
        }
    }
    val o = offer ?: return
    val tracks = runCatching {
        Gson().fromJson<List<dev.featheros.client.network.MTrack>>(o.payload["tracks"], object : com.google.gson.reflect.TypeToken<List<dev.featheros.client.network.MTrack>>() {}.type)
    }.getOrNull().orEmpty()
    if (tracks.isEmpty()) return
    val index = runCatching { o.payload["index"].asInt }.getOrDefault(0).coerceIn(0, tracks.size - 1)
    val position = runCatching { o.payload["position"].asDouble }.getOrDefault(0.0)
    androidx.compose.foundation.layout.Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(top = 56.dp), contentAlignment = Alignment.TopCenter) {
        InkCard(Modifier.fillMaxWidth(), radius = 22.dp) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                LineIcon("music", size = 22.dp, color = androidx.compose.ui.graphics.Color.White)
                Column(Modifier.weight(1f)) {
                    T("Continue from ${o.from}", size = 12.5.sp, color = C.OnInkMuted)
                    T(tracks[index].title.ifBlank { tracks[index].name }, size = 15.sp, weight = FontWeight.SemiBold, color = androidx.compose.ui.graphics.Color.White, maxLines = 1)
                }
                PillButton("Play", small = true) {
                    val ctx = media.ctx
                    val token = store.loadToken()
                    if (ctx != null && token != null) {
                        dev.featheros.client.media.MusicPlayer.play(context, tracks, index, { p -> ctx.url(p) })
                        scope.launch {
                            delay(1200)
                            dev.featheros.client.media.MusicPlayer.seek(position)
                            Together.takeHandoff(state.endpoint.url, token)
                        }
                    }
                    offer = null
                }
                T("Not now", size = 13.sp, color = C.OnInkMuted, modifier = Modifier.clickable {
                    val token = store.loadToken()
                    if (token != null) scope.launch { Together.takeHandoff(state.endpoint.url, token) }
                    offer = null
                })
            }
        }
    }
}

/** Tells the server whether this phone is on the home network (for arrival triggers). */
suspend fun reportPresence(context: Context, store: TokenStore, base: String, home: Boolean) {
    val token = store.loadToken() ?: return
    if (store.getText("presence_sent") == home.toString()) return
    val http = FeatherApiClient.defaultHttpClient()
    val ok = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder().url("${base.trimEnd('/')}/api/v1/presence").header("Authorization", "Bearer $token")
                .post("""{"home":$home}""".toRequestBody("application/json".toMediaType())).build()
            http.newCall(req).execute().use { it.isSuccessful }
        }.getOrDefault(false)
    }
    if (ok) store.setText("presence_sent", home.toString())
}
