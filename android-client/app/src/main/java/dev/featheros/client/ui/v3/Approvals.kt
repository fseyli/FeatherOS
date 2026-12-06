package dev.featheros.client.ui.v3

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.google.gson.Gson
import com.google.gson.reflect.TypeToken
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.RouteKind
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

/** A sign-in or admin action waiting for this phone (server: api/approvals.rs). */
data class PendingApproval(
    val id: Long,
    val kind: String,
    val summary: String,
    val ip: String?,
    val agent: String?,
    val createdAt: Long,
    val expiresAt: Long,
    val choices: List<Int>,
)

private val http by lazy { FeatherApiClient.defaultHttpClient() }
private val gson = Gson()

private suspend fun fetchPending(base: String, token: String): List<PendingApproval> = withContext(Dispatchers.IO) {
    runCatching {
        val req = Request.Builder().url("${base.trimEnd('/')}/api/v1/approvals").header("Authorization", "Bearer $token").get().build()
        http.newCall(req).execute().use { r ->
            if (!r.isSuccessful) emptyList()
            else gson.fromJson<List<PendingApproval>>(r.body?.string().orEmpty(), object : TypeToken<List<PendingApproval>>() {}.type) ?: emptyList()
        }
    }.getOrDefault(emptyList())
}

private suspend fun answer(base: String, token: String, id: Long, approve: Boolean, code: Int?): String? = withContext(Dispatchers.IO) {
    runCatching {
        val body = gson.toJson(mapOf("approve" to approve, "code" to code)).toRequestBody("application/json".toMediaType())
        val req = Request.Builder().url("${base.trimEnd('/')}/api/v1/approvals/$id").header("Authorization", "Bearer $token").post(body).build()
        http.newCall(req).execute().use { r ->
            if (r.isSuccessful) null
            else runCatching { gson.fromJson(r.body?.string(), Map::class.java)["error"] as? String }.getOrNull() ?: "The server answered ${r.code}"
        }
    }.getOrElse { it.message ?: "Couldn't reach the server" }
}

/** Short device description from a browser's user agent ("Chrome on Windows"). */
private fun describe(agent: String?): String {
    val a = agent ?: return "a browser"
    val browser = when {
        "Edg/" in a -> "Edge"
        "Firefox/" in a -> "Firefox"
        "Chrome/" in a -> "Chrome"
        "Safari/" in a -> "Safari"
        else -> "A browser"
    }
    val os = when {
        "Windows" in a -> "Windows"
        "Mac OS" in a || "Macintosh" in a -> "a Mac"
        "Android" in a -> "Android"
        "iPhone" in a || "iPad" in a -> "iOS"
        "Linux" in a -> "Linux"
        else -> null
    }
    return if (os != null) "$browser on $os" else browser
}

/**
 * While the app is open, checks every few seconds for sign-ins or admin
 * actions waiting for this phone, and shows them as a sheet over everything.
 */
@Composable
fun ApprovalWatcher(store: TokenStore, state: ServerState) {
    var pending by remember { mutableStateOf<PendingApproval?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val scope = rememberCoroutineScope()

    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (true) {
                val token = store.loadToken()
                val base = state.endpoint.url
                if (token != null && base.isNotBlank() && state.endpoint.routeKind != RouteKind.OFFLINE) {
                    val list = fetchPending(base, token)
                    val now = System.currentTimeMillis() / 1000
                    val next = list.firstOrNull { it.expiresAt > now }
                    if (next?.id != pending?.id) message = null
                    pending = next
                }
                delay(3_000)
            }
        }
    }

    val p = pending ?: return
    val decide: (Boolean, Int?) -> Unit = { approve, code ->
        val token = store.loadToken()
        val base = state.endpoint.url
        if (token != null) scope.launch {
            val err = answer(base, token, p.id, approve, code)
            if (err == null) {
                pending = null
                message = null
            } else {
                message = err
                pending = null
            }
        }
    }

    Box(Modifier.fillMaxSize().background(Color(0x99000000)).clickable(enabled = false) {}, contentAlignment = Alignment.BottomCenter) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(topStart = 32.dp, topEnd = 32.dp)).background(C.Surface)
                .navigationBarsPadding().padding(horizontal = 22.dp, vertical = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Box(Modifier.size(52.dp).clip(RoundedCornerShape(18.dp)).background(C.Ink), contentAlignment = Alignment.Center) {
                LineIcon(if (p.kind == "login") "lock" else "shield", size = 24.dp, color = Color.White)
            }
            T(if (p.kind == "login") "Is this you signing in?" else "Approve this action?", size = 22.sp, weight = FontWeight.SemiBold)
            T(p.summary, size = 15.sp)
            T(listOfNotNull(describe(p.agent), p.ip).joinToString(" · "), size = 13.sp, color = C.Muted)
            T("Tap the number shown on your computer:", size = 14.sp, weight = FontWeight.SemiBold)
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                p.choices.forEach { n ->
                    Box(
                        Modifier.weight(1f).height(72.dp).clip(RoundedCornerShape(20.dp)).background(C.Ink)
                            .semantics { contentDescription = "Number $n" }
                            .clickable { decide(true, n) },
                        contentAlignment = Alignment.Center,
                    ) {
                        T(n.toString(), size = 30.sp, weight = FontWeight.Bold, color = Color.White)
                    }
                }
            }
            PillButton("It wasn't me — deny", Modifier.fillMaxWidth(), danger = true) { decide(false, null) }
            message?.let { T(it, size = 13.sp, color = C.Bad) }
        }
    }
}
