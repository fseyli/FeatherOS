package dev.featheros.client.media

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import android.os.Bundle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import dev.featheros.client.network.MTrack
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The app's side of Feather Music: a controller for [PlaybackService],
 * plus the state the screens draw (queue, position, playing).
 */
object MusicPlayer {
    private val DIRECT = Regex("\\.(mp3|m4a|aac|flac|ogg|oga|opus|wav)$", RegexOption.IGNORE_CASE)
    private var controller: MediaController? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    var queue by mutableStateOf<List<MTrack>>(emptyList())
        private set
    var index by mutableIntStateOf(0)
        private set
    var playing by mutableStateOf(false)
        private set
    var position by mutableDoubleStateOf(0.0)
        private set
    var duration by mutableDoubleStateOf(0.0)
        private set
    var shuffle by mutableStateOf(false)
        private set
    val current: MTrack? get() = queue.getOrNull(index)

    /** Called with a track once it has played for 30 s (or half of a short one). */
    var onPlayed: ((MTrack, Double) -> Unit)? = null
    private var counted = -1L

    private fun connect(ctx: Context, then: (MediaController) -> Unit) {
        controller?.let { return then(it) }
        val token = SessionToken(ctx, ComponentName(ctx, PlaybackService::class.java))
        val future = MediaController.Builder(ctx, token).buildAsync()
        future.addListener({
            val c = runCatching { future.get() }.getOrNull() ?: return@addListener
            controller = c
            c.addListener(object : Player.Listener {
                override fun onIsPlayingChanged(isPlaying: Boolean) { playing = isPlaying }
                override fun onMediaItemTransition(item: MediaItem?, reason: Int) {
                    index = c.currentMediaItemIndex
                    counted = -1
                }
                override fun onShuffleModeEnabledChanged(enabled: Boolean) { shuffle = enabled }
            })
            then(c)
            tick()
        }, ContextCompat.getMainExecutor(ctx))
    }

    private var ticking = false
    private fun tick() {
        if (ticking) return
        ticking = true
        scope.launch {
            while (true) {
                controller?.let { c ->
                    position = c.currentPosition / 1000.0
                    duration = c.duration.takeIf { it > 0 }?.div(1000.0) ?: (current?.duration ?: 0.0)
                    val t = current
                    if (t != null && counted != t.id && c.isPlaying && (position >= 30 || (duration > 0 && position >= duration / 2))) {
                        counted = t.id
                        onPlayed?.invoke(t, position)
                    }
                }
                delay(500)
            }
        }
    }

    /** Plays [tracks] from [start]; [url] turns a server path into a media-link URL. */
    fun play(ctx: Context, tracks: List<MTrack>, start: Int, url: (String) -> String, shuffled: Boolean = false) {
        if (tracks.isEmpty()) return
        queue = tracks
        index = start
        val items = tracks.map { t -> item(ctx, t, url) }
        connect(ctx) { c ->
            c.shuffleModeEnabled = shuffled
            c.setMediaItems(items, start, 0)
            c.prepare()
            c.play()
        }
    }

    internal fun item(ctx: Context, t: MTrack, url: (String) -> String): MediaItem {
        val local = Offline.local(ctx, "music", t.id)
        val uri = local?.let { Uri.fromFile(it) } ?: Uri.parse(url(if (DIRECT.containsMatchIn(t.name)) "/music/items/${t.id}/file" else "/music/items/${t.id}/stream"))
        val extras = Bundle().apply {
            putDouble(PlaybackService.EXTRA_GAIN, t.albumGain ?: t.trackGain ?: 0.0)
            putLong(PlaybackService.EXTRA_TRACK, t.id)
        }
        val meta = MediaMetadata.Builder()
            .setTitle(t.title)
            .setArtist(t.artist)
            .setAlbumTitle(t.album)
            .setExtras(extras)
            .apply { if (t.thumb != null) setArtworkUri(Uri.parse(url("/music/items/${t.id}/thumb?size=preview&v=${t.thumb}"))) }
            .build()
        return MediaItem.Builder().setMediaId(t.id.toString()).setUri(uri).setMediaMetadata(meta).build()
    }

    fun toggle() { controller?.let { if (it.isPlaying) it.pause() else it.play() } }
    fun pause() { controller?.pause() }
    fun next() { controller?.seekToNextMediaItem() }
    fun previous() { controller?.let { if (it.currentPosition > 3000) it.seekTo(0) else it.seekToPreviousMediaItem() } }
    fun seek(seconds: Double) { controller?.seekTo((seconds * 1000).toLong()) }
    fun jump(i: Int) { controller?.seekTo(i, 0) }
    fun shuffleOn(on: Boolean) { controller?.shuffleModeEnabled = on }
}
