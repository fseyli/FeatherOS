package dev.featheros.client.ui.v3.media

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.media3.common.Player
import com.google.gson.Gson
import com.google.gson.JsonObject
import com.google.gson.reflect.TypeToken
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.ui.v3.T
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import kotlin.math.abs

/** Which video a watch-together room plays (to join with a code). */
suspend fun roomItem(ctx: MediaCtx, code: String): Long? =
    runCatching { ctx.get("/movies/together/${code.trim().uppercase()}/item", object : TypeToken<JsonObject>() {})["itemId"].asLong }.getOrNull()

/**
 * Watch together on the phone: the same rooms as the web dashboard. Play,
 * pause and seeking are shared; joining asks the others for where they are.
 */
@Composable
fun WatchTogether(ctx: MediaCtx?, player: Player, itemId: Long, initialRoom: String?, modifier: Modifier = Modifier) {
    var room by remember(itemId) { mutableStateOf(initialRoom) }
    var note by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    DisposableEffect(room, player) {
        val code = room
        if (ctx == null || code == null) return@DisposableEffect onDispose {}
        var remote = false
        val gson = Gson()
        val url = ctx.baseUrl.trimEnd('/').replaceFirst("http", "ws") + "/api/v1/media/movies/together/$code"
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        lateinit var ws: WebSocket
        fun send(type: String) = ws.send(gson.toJson(mapOf("type" to type, "position" to player.currentPosition / 1000.0)))
        val listener = object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                if (!remote && player.playbackState == Player.STATE_READY) send(if (isPlaying) "play" else "pause")
            }
            override fun onPositionDiscontinuity(old: Player.PositionInfo, new: Player.PositionInfo, reason: Int) {
                if (!remote && reason == Player.DISCONTINUITY_REASON_SEEK) send("seek")
            }
        }
        ws = FeatherApiClient.defaultHttpClient().newWebSocket(
            Request.Builder().url(url).header("Authorization", "Bearer ${ctx.deviceToken}").build(),
            object : WebSocketListener() {
                override fun onMessage(webSocket: WebSocket, text: String) {
                    val m = runCatching { gson.fromJson(text, JsonObject::class.java) }.getOrNull() ?: return
                    val type = m["type"]?.asString ?: return
                    val from = m["from"]?.asString ?: "Someone"
                    main.post {
                        when (type) {
                            "joined", "left" -> {
                                note = "$from ${if (type == "joined") "joined" else "left"}"
                                if (type == "joined") send(if (player.isPlaying) "play" else "pause")
                            }
                            else -> {
                                remote = true
                                m["position"]?.asDouble?.let { p -> if (abs(player.currentPosition / 1000.0 - p) > 1.5) player.seekTo((p * 1000).toLong()) }
                                if (type == "play") player.play()
                                if (type == "pause") player.pause()
                                main.postDelayed({ remote = false }, 400)
                            }
                        }
                    }
                }
                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    main.post { note = "Watch together lost its connection" }
                }
            },
        )
        player.addListener(listener)
        onDispose {
            player.removeListener(listener)
            ws.close(1000, null)
        }
    }

    Box(modifier.statusBarsPadding().padding(12.dp)) {
        val label = room?.let { "Together · $it" } ?: "Watch together"
        Box(
            Modifier.clip(CircleShape).background(Color(0x88000000)).clickable(enabled = room == null && ctx != null) {
                val c = ctx ?: return@clickable
                scope.launch {
                    room = runCatching {
                        mediaApi.call(c.baseUrl, c.deviceToken, "POST", "/movies/together", mapOf("itemId" to itemId), object : TypeToken<JsonObject>() {})["room"].asString
                    }.getOrNull()
                    note = room?.let { "Share this code: $it" } ?: "Couldn't start watching together"
                }
            }.padding(horizontal = 14.dp, vertical = 9.dp),
        ) { T(label, size = 13.sp, weight = FontWeight.SemiBold, color = Color.White) }
        note?.let { T(it, size = 12.sp, color = Color.White, modifier = Modifier.padding(top = 44.dp)) }
    }
}
