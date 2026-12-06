package dev.featheros.client.ui.v3.media

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import com.google.gson.reflect.TypeToken
import dev.featheros.client.network.MediaApi
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.ui.v3.LineIcon
import dev.featheros.client.ui.v3.PillButton
import dev.featheros.client.ui.v3.ServerState
import dev.featheros.client.ui.v3.T

/** Full-screen media (photo viewer, video player) hides the tab bar and mini player. */
object Chrome {
    var fullScreen by mutableStateOf(0)
}

@Composable
fun FullScreen() {
    androidx.compose.runtime.DisposableEffect(Unit) {
        Chrome.fullScreen++
        onDispose { Chrome.fullScreen-- }
    }
}

/** One media API for the whole app (it caches the media-link token). */
val mediaApi = MediaApi()

/** What the media screens need to talk to the server. */
class MediaCtx(val baseUrl: String, val deviceToken: String, val link: String) {
    fun url(path: String) = mediaApi.url(baseUrl, link, path)
    suspend fun <T> get(path: String, type: TypeToken<T>): T = mediaApi.get(baseUrl, deviceToken, path, type)
    suspend fun send(method: String, path: String, body: Any? = null) = mediaApi.send(baseUrl, deviceToken, method, path, body)
}

/** Null until the server answers; the error explains why it can't. */
class MediaConn {
    var ctx by mutableStateOf<MediaCtx?>(null)
    var error by mutableStateOf<String?>(null)
}

@Composable
fun rememberMedia(store: TokenStore, state: ServerState): MediaConn {
    val conn = remember { MediaConn() }
    val url = state.endpoint.url
    LaunchedEffect(url, state.online) {
        val token = store.loadToken()
        if (!state.online || url.isBlank() || token == null) {
            if (conn.ctx == null) conn.error = if (state.endpoint.url.isBlank()) null else "Your server isn't reachable right now."
            return@LaunchedEffect
        }
        runCatching { mediaApi.linkToken(url, token) }
            .onSuccess {
                conn.ctx = MediaCtx(url, token, it)
                conn.error = null
            }
            .onFailure { conn.error = it.message }
    }
    return conn
}

/** Loads JSON once per key; `data` stays null while loading. */
class Loaded<T> {
    var data by mutableStateOf<T?>(null)
    var error by mutableStateOf<String?>(null)
}

@Composable
fun <T> load(ctx: MediaCtx?, path: String?, type: TypeToken<T>, vararg keys: Any?): Loaded<T> {
    val l = remember(path) { Loaded<T>() }
    LaunchedEffect(ctx, path, *keys) {
        if (ctx == null || path == null) return@LaunchedEffect
        runCatching { ctx.get(path, type) }.onSuccess { l.data = it; l.error = null }.onFailure { l.error = it.message }
    }
    return l
}

@Composable
fun Art(url: String?, modifier: Modifier, radius: Dp = 14.dp, placeholder: String? = null, contentScale: ContentScale = ContentScale.Crop) {
    Box(modifier.clip(RoundedCornerShape(radius)).background(C.Surface3), contentAlignment = Alignment.Center) {
        if (placeholder != null) T(placeholder, size = 12.5.sp, weight = FontWeight.SemiBold, color = C.Muted, modifier = Modifier.padding(8.dp), maxLines = 3)
        if (url != null) AsyncImage(url, null, contentScale = contentScale, modifier = Modifier.matchParentSize())
    }
}

@Composable
fun EmptyNote(icon: String, title: String, body: String) {
    Column(Modifier.fillMaxWidth().padding(vertical = 40.dp, horizontal = 12.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.size(52.dp).clip(RoundedCornerShape(16.dp)).background(C.Ink), contentAlignment = Alignment.Center) { LineIcon(icon, size = 24.dp, color = androidx.compose.ui.graphics.Color.White) }
        T(title, size = 17.sp, weight = FontWeight.SemiBold)
        androidx.compose.material3.Text(body, style = androidx.compose.ui.text.TextStyle(fontSize = 13.5.sp, color = C.Muted, textAlign = TextAlign.Center))
    }
}

@Composable
fun ErrorNote(text: String) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(C.WarnSoft).padding(14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        LineIcon("alert", size = 18.dp, color = C.WarnInk)
        T(text, size = 13.5.sp, color = C.WarnInk, modifier = Modifier.weight(1f))
    }
}

/** A round icon button. */
@Composable
fun RoundButton(icon: String, label: String, modifier: Modifier = Modifier, size: Dp = 44.dp, dark: Boolean = false, onClick: () -> Unit) {
    Box(
        modifier
            .size(size)
            .clip(CircleShape)
            .background(if (dark) C.Fill else C.Surface3)
            .semantics { contentDescription = label }
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { LineIcon(icon, size = size * 0.42f, color = if (dark) C.OnFill else C.Text) }
}

/** Header used by Music and Movies: back arrow, title, optional subtitle. */
@Composable
fun AppHeader(title: String, sub: String? = null, onBack: (() -> Unit)?, trailing: @Composable (() -> Unit)? = null) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        if (onBack != null) RoundButton("arrowLeft", "Back", size = 40.dp, onClick = onBack)
        Column(Modifier.weight(1f)) {
            T(title, size = 28.sp, weight = FontWeight.SemiBold, tracking = (-0.8).sp, maxLines = 1)
            if (sub != null) T(sub, size = 13.sp, color = C.Muted, maxLines = 1)
        }
        trailing?.invoke()
    }
}

fun clock(secs: Double?): String {
    val s = (secs ?: 0.0).toLong().coerceAtLeast(0)
    val h = s / 3600
    val m = (s % 3600) / 60
    val r = s % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, r) else "%d:%02d".format(m, r)
}

fun runtime(secs: Double?): String {
    val m = ((secs ?: 0.0) / 60).toInt()
    return if (m >= 60) "${m / 60} h ${m % 60} min" else "$m min"
}

@Composable
fun SmallPill(text: String, icon: String? = null, onClick: () -> Unit) = PillButton(text, icon = icon, small = true, onClick = onClick)
