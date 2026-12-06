package dev.featheros.client.media

import android.app.PendingIntent
import android.content.Intent
import android.os.Bundle
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import com.google.gson.reflect.TypeToken
import dev.featheros.client.MainActivity
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.MAlbum
import dev.featheros.client.network.MAlbumDetail
import dev.featheros.client.network.MPlaylist
import dev.featheros.client.network.MPlaylistDetail
import dev.featheros.client.network.MTrack
import dev.featheros.client.network.MediaApi
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.security.TokenStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlin.math.pow

/**
 * Feather Music keeps playing with the screen off: the player lives in this
 * service, and the media session gives the lock screen, notification,
 * headphones and Bluetooth controls. As a media *library* it also shows up in
 * Android Auto: Albums, Playlists and Downloaded, plus search.
 */
class PlaybackService : MediaLibraryService() {
    private var session: MediaLibrarySession? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val api = MediaApi()

    override fun onCreate() {
        super.onCreate()
        val player = ExoPlayer.Builder(this)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        // Volume levelling from the song's ReplayGain tag, never louder than full.
        player.addListener(object : Player.Listener {
            override fun onMediaItemTransition(item: MediaItem?, reason: Int) {
                val db = item?.mediaMetadata?.extras?.getDouble(EXTRA_GAIN, 0.0) ?: 0.0
                player.volume = 10.0.pow(db / 20).toFloat().coerceIn(0.05f, 1f)
            }
        })
        val open = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java).putExtra(dev.featheros.client.widget.StatusWidget.EXTRA_TAB, "music").addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaLibrarySession.Builder(this, player, Library()).setSessionActivity(open).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaLibrarySession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        val player = session?.player
        if (player == null || !player.playWhenReady || player.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        session?.run {
            player.release()
            release()
        }
        session = null
        super.onDestroy()
    }

    // ---- Library for Android Auto ------------------------------------------------

    private class Conn(val base: String, val token: String, val link: String) {
        fun url(path: String) = MediaApi().url(base, link, path)
    }

    private suspend fun conn(): Conn? {
        val store = TokenStore(this)
        val token = store.loadToken() ?: return null
        val ep = ServerDiscovery.resolve(this, FeatherApiClient(), store)
        if (ep.routeKind == RouteKind.OFFLINE || ep.url.isBlank()) return null
        val link = runCatching { api.linkToken(ep.url, token) }.getOrNull() ?: return null
        return Conn(ep.url, token, link)
    }

    private fun folder(id: String, title: String, art: android.net.Uri? = null) = MediaItem.Builder()
        .setMediaId(id)
        .setMediaMetadata(
            MediaMetadata.Builder().setTitle(title).setIsBrowsable(true).setIsPlayable(false)
                .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED).apply { if (art != null) setArtworkUri(art) }.build(),
        )
        .build()

    private fun playable(c: Conn?, t: MTrack): MediaItem {
        val base = MusicPlayer.item(this, t) { p -> c?.url(p) ?: "" }
        return base.buildUpon()
            .setMediaId("track:${t.id}")
            .setMediaMetadata(base.mediaMetadata.buildUpon().setIsBrowsable(false).setIsPlayable(true).build())
            .build()
    }

    /** Runs [block] off the main thread and hands the result to Media3. */
    private fun <T> future(block: suspend () -> T): ListenableFuture<T> {
        val f = SettableFuture.create<T>()
        scope.launch { runCatching { block() }.onSuccess { f.set(it) }.onFailure { f.setException(it) } }
        return f
    }

    private suspend fun children(parentId: String): List<MediaItem> {
        if (parentId == ROOT) {
            return listOf(folder(ALBUMS, "Albums"), folder(PLAYLISTS, "Playlists"), folder(OFFLINE, "Downloaded"))
        }
        if (parentId == OFFLINE) {
            Offline.load(this)
            val c = conn()
            return Offline.entries.filter { it.kind == "music" && it.done }.map { e ->
                playable(c, MTrack(e.id, e.title, e.title, e.subtitle, "", null, null, null, e.duration, e.thumb, null, null, e.size))
            }
        }
        val c = conn() ?: return emptyList()
        return when {
            parentId == ALBUMS -> api.get(c.base, c.token, "/music/albums?limit=200", object : TypeToken<List<MAlbum>>() {})
                .map { a -> folder("album:${a.id}", "${a.name} · ${a.artist}", a.coverId?.let { android.net.Uri.parse(c.url("/music/items/$it/thumb?size=preview&v=${a.coverThumb ?: 0}")) }) }
            parentId == PLAYLISTS -> api.get(c.base, c.token, "/music/playlists", object : TypeToken<List<MPlaylist>>() {})
                .map { p -> folder("playlist:${p.id}", p.name) }
            parentId.startsWith("album:") -> api.get(c.base, c.token, "/music/albums/${parentId.removePrefix("album:")}", object : TypeToken<MAlbumDetail>() {})
                .tracks.map { playable(c, it) }
            parentId.startsWith("playlist:") -> api.get(c.base, c.token, "/music/playlists/${parentId.removePrefix("playlist:")}", object : TypeToken<MPlaylistDetail>() {})
                .tracks.map { playable(c, it) }
            else -> emptyList()
        }
    }

    private inner class Library : MediaLibrarySession.Callback {
        override fun onGetLibraryRoot(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, params: LibraryParams?): ListenableFuture<LibraryResult<MediaItem>> =
            com.google.common.util.concurrent.Futures.immediateFuture(LibraryResult.ofItem(folder(ROOT, "Feather Music"), params))

        override fun onGetChildren(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            parentId: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = future {
            val all = children(parentId)
            val from = (page * pageSize).coerceAtMost(all.size)
            LibraryResult.ofItemList(ImmutableList.copyOf(all.subList(from, (from + pageSize).coerceAtMost(all.size))), params)
        }

        override fun onSearch(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, params: LibraryParams?): ListenableFuture<LibraryResult<Void>> {
            scope.launch {
                val n = searchTracks(query).size
                session.notifySearchResultChanged(browser, query, n, params)
            }
            return com.google.common.util.concurrent.Futures.immediateFuture(LibraryResult.ofVoid())
        }

        override fun onGetSearchResult(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = future {
            val all = searchTracks(query)
            val from = (page * pageSize).coerceAtMost(all.size)
            LibraryResult.ofItemList(ImmutableList.copyOf(all.subList(from, (from + pageSize).coerceAtMost(all.size))), params)
        }

        /** Android Auto sends media ids only: turn them into playable songs. */
        override fun onAddMediaItems(mediaSession: MediaSession, controller: MediaSession.ControllerInfo, mediaItems: MutableList<MediaItem>): ListenableFuture<MutableList<MediaItem>> = future {
            if (mediaItems.all { it.localConfiguration != null }) return@future mediaItems
            val c = conn()
            mediaItems.map { item ->
                val id = item.mediaId.removePrefix("track:").toLongOrNull()
                if (item.localConfiguration != null || id == null || c == null) item
                else runCatching {
                    val t = api.get(c.base, c.token, "/music/tracks?ids=$id", object : TypeToken<List<MTrack>>() {}).firstOrNull()
                    t?.let { playable(c, it) }
                }.getOrNull() ?: item
            }.toMutableList()
        }
    }

    private suspend fun searchTracks(query: String): List<MediaItem> {
        val c = conn() ?: return emptyList()
        data class Found(val tracks: List<MTrack>)
        return runCatching { api.get(c.base, c.token, "/music/search?q=${MediaApi.q(query)}", object : TypeToken<Found>() {}).tracks.map { playable(c, it) } }
            .getOrDefault(emptyList())
    }

    companion object {
        const val EXTRA_GAIN = "feather_gain"
        const val EXTRA_TRACK = "feather_track"
        private const val ROOT = "root"
        private const val ALBUMS = "albums"
        private const val PLAYLISTS = "playlists"
        private const val OFFLINE = "offline"
    }
}
