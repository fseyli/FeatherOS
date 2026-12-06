package dev.featheros.client.ui.v3.media

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.clickable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.PlayerView
import com.google.gson.reflect.TypeToken
import dev.featheros.client.media.MusicPlayer
import dev.featheros.client.media.Offline
import dev.featheros.client.network.VDetails
import dev.featheros.client.network.VHls
import dev.featheros.client.ui.v3.LineIcon
import dev.featheros.client.ui.v3.T
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** A simple video for Gallery: plays the original file from the server. */
@OptIn(UnstableApi::class)
@Composable
fun VideoView(url: String, modifier: Modifier) {
    val context = LocalContext.current
    val player = remember(url) {
        ExoPlayer.Builder(context).build().apply {
            setMediaItem(MediaItem.fromUri(url))
            prepare()
            playWhenReady = true
        }
    }
    DisposableEffect(player) { onDispose { player.release() } }
    AndroidView({ PlayerView(it).apply { this.player = player } }, modifier)
}

/**
 * Feather Movies player. The phone plays most files as they are (MKV, MP4,
 * HEVC, AC-3...). If it can't, the server converts the video (HLS). A
 * downloaded copy plays with no connection. Progress is saved every 10 s.
 */
@OptIn(UnstableApi::class)
@Composable
fun MoviePlayer(ctx: MediaCtx?, id: Long, onClose: () -> Unit, onNext: (Long) -> Unit, room: String? = null) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var details by remember(id) { mutableStateOf<VDetails?>(null) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var hlsSession by remember(id) { mutableStateOf<String?>(null) }
    var pos by remember(id) { mutableDoubleStateOf(0.0) }
    val local = remember(id) { Offline.local(context, "movies", id) }
    val player = remember(id) {
        val http = DefaultHttpDataSource.Factory().apply {
            if (ctx != null) setDefaultRequestProperties(mapOf("Authorization" to "Bearer ${ctx.deviceToken}"))
        }
        ExoPlayer.Builder(context)
            .setMediaSourceFactory(DefaultMediaSourceFactory(DefaultDataSource.Factory(context, http)))
            .setHandleAudioBecomingNoisy(true)
            .build()
    }

    fun save() {
        val p = player.currentPosition / 1000.0
        if (ctx != null && p > 0) scope.launch { runCatching { ctx.send("PUT", "/movies/details/$id/progress", mapOf("position" to p)) } }
    }

    LaunchedEffect(id) {
        MusicPlayer.pause()
        if (ctx != null) runCatching { ctx.get("/movies/details/$id", object : TypeToken<VDetails>() {}) }.onSuccess { details = it }.onFailure { if (local == null) error = it.message }
        val d = details
        val start = d?.item?.takeIf { !it.completed && it.position > 30 }?.position ?: 0.0
        val base = ctx?.baseUrl?.trimEnd('/') ?: ""
        val subs = d?.subtitles.orEmpty().filter { !it.bitmap && ctx != null }.map {
            MediaItem.SubtitleConfiguration.Builder(Uri.parse("$base/api/v1/media/movies/details/$id/subtitles/${it.key}"))
                .setMimeType(MimeTypes.TEXT_VTT).setLabel(it.label).build()
        }
        val uri = local?.let { Uri.fromFile(it) } ?: Uri.parse("$base/api/v1/media/movies/items/$id/file")
        if (local == null && ctx == null) {
            error = "Connect to your server, or download this video to watch it offline."
            return@LaunchedEffect
        }
        player.setMediaItem(MediaItem.Builder().setUri(uri).setSubtitleConfigurations(subs).build(), (start * 1000).toLong())
        player.prepare()
        player.playWhenReady = true
    }

    DisposableEffect(player) {
        val listener = object : Player.Listener {
            override fun onPlayerError(e: PlaybackException) {
                // The phone can't decode this file: ask the server to convert it.
                if (hlsSession != null || ctx == null || local != null) {
                    error = "This video can't play here. ${e.errorCodeName}"
                    return
                }
                val at = player.currentPosition
                scope.launch {
                    runCatching { ctx.mediaApiCall("/movies/details/$id/hls") }
                        .onSuccess { r ->
                            hlsSession = r.session
                            player.setMediaItem(MediaItem.Builder().setUri("${ctx.baseUrl.trimEnd('/')}${r.playlist}").setMimeType(MimeTypes.APPLICATION_M3U8).build(), at)
                            player.prepare()
                            player.play()
                        }
                        .onFailure { error = it.message }
                }
            }
            override fun onPlaybackStateChanged(state: Int) {
                if (state == Player.STATE_ENDED) {
                    save()
                    details?.next?.let { onNext(it.id) }
                }
            }
            override fun onIsPlayingChanged(isPlaying: Boolean) { if (!isPlaying) save() }
        }
        player.addListener(listener)
        onDispose {
            save()
            player.removeListener(listener)
            player.release()
            hlsSession?.let { s -> ctx?.let { c -> kotlinx.coroutines.GlobalScope.launch { runCatching { c.send("DELETE", "/movies/hls/$s/stop") } } } }
        }
    }
    LaunchedEffect(player) {
        var n = 0
        while (true) {
            delay(1000)
            pos = player.currentPosition / 1000.0
            if (++n % 10 == 0 && player.isPlaying) save()
        }
    }
    BackHandler { onClose() }
    FullScreen()
    // Landscape, with the status and navigation bars hidden while watching.
    DisposableEffect(Unit) {
        val activity = context as? android.app.Activity
        val window = activity?.window
        val before = activity?.requestedOrientation
        activity?.requestedOrientation = android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        val bars = window?.let { androidx.core.view.WindowCompat.getInsetsController(it, it.decorView) }
        bars?.systemBarsBehavior = androidx.core.view.WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars?.hide(androidx.core.view.WindowInsetsCompat.Type.systemBars())
        window?.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        onDispose {
            bars?.show(androidx.core.view.WindowInsetsCompat.Type.systemBars())
            window?.clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            activity?.requestedOrientation = before ?: android.content.pm.ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        }
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView({ PlayerView(it).apply { this.player = player; setShowSubtitleButton(true) } }, Modifier.fillMaxSize())
        Box(
            Modifier.statusBarsPadding().padding(12.dp).size(40.dp).clip(CircleShape).background(Color(0x88000000)).clickable(onClick = onClose),
            contentAlignment = Alignment.Center,
        ) { LineIcon("arrowLeft", size = 20.dp, color = Color.White) }
        WatchTogether(ctx, player, id, room, Modifier.align(Alignment.TopEnd))
        val intro = details?.intro
        if (intro != null && pos >= intro.start && pos < intro.end - 1) {
            Box(
                Modifier.align(Alignment.BottomEnd).navigationBarsPadding().padding(end = 20.dp, bottom = 90.dp).clip(CircleShape).background(Color.White)
                    .clickable { player.seekTo((intro.end * 1000).toLong()) }.padding(horizontal = 18.dp, vertical = 10.dp),
            ) { T("Skip intro", size = 14.sp, weight = FontWeight.SemiBold, color = Color.Black) }
        }
        val next = details?.next
        val credits = details?.creditsStart
        if (next != null && credits != null && pos >= credits) {
            Box(
                Modifier.align(Alignment.BottomEnd).navigationBarsPadding().padding(end = 20.dp, bottom = 90.dp).clip(CircleShape).background(Color.White)
                    .clickable { save(); onNext(next.id) }.padding(horizontal = 18.dp, vertical = 10.dp),
            ) { T("Next: ${next.title}", size = 14.sp, weight = FontWeight.SemiBold, color = Color.Black, maxLines = 1) }
        }
        error?.let {
            Box(Modifier.align(Alignment.Center).padding(24.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(16.dp)).background(Color(0xDD000000)).padding(18.dp)) {
                T(it, size = 14.sp, color = Color.White)
            }
        }
    }
}

private suspend fun MediaCtx.mediaApiCall(path: String): VHls =
    mediaApi.call(baseUrl, deviceToken, "POST", path, emptyMap<String, Any>(), object : TypeToken<VHls>() {})
