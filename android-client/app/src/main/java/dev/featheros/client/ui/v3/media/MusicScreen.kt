package dev.featheros.client.ui.v3.media

import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import kotlinx.coroutines.launch
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.gson.reflect.TypeToken
import dev.featheros.client.media.MusicPlayer
import dev.featheros.client.media.Offline
import dev.featheros.client.media.OfflineEntry
import dev.featheros.client.network.MAlbum
import dev.featheros.client.network.MAlbumDetail
import dev.featheros.client.network.MArtist
import dev.featheros.client.network.MPlaylist
import dev.featheros.client.network.MPlaylistDetail
import dev.featheros.client.network.MTrack
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.ui.v3.LineIcon
import dev.featheros.client.ui.v3.PillButton
import dev.featheros.client.ui.v3.Segmented
import dev.featheros.client.ui.v3.ServerState
import dev.featheros.client.ui.v3.T

private sealed interface MDetail {
    data class Album(val a: MAlbum) : MDetail
    data class Artist(val a: MArtist) : MDetail
    data class Playlist(val p: MPlaylist) : MDetail
}

@Composable
fun MusicScreen(store: TokenStore, state: ServerState, onClose: () -> Unit) {
    val conn = rememberMedia(store, state)
    val ctx = conn.ctx
    val context = LocalContext.current
    var section by remember { mutableIntStateOf(0) }
    var detail by remember { mutableStateOf<MDetail?>(null) }
    BackHandler { if (detail != null) detail = null else onClose() }
    Offline.load(context)

    val albums = load(ctx, if (section == 0) "/music/albums?sort=recent&limit=1000" else null, object : TypeToken<List<MAlbum>>() {})
    val artists = load(ctx, if (section == 1) "/music/artists" else null, object : TypeToken<List<MArtist>>() {})
    val playlists = load(ctx, if (section == 2) "/music/playlists" else null, object : TypeToken<List<MPlaylist>>() {})
    val tracks: Loaded<List<MTrack>> = when (val d = detail) {
        is MDetail.Album -> load(ctx, "/music/albums/${d.a.id}", object : TypeToken<MAlbumDetail>() {}).let { l -> Loaded<List<MTrack>>().also { it.data = l.data?.tracks; it.error = l.error } }
        is MDetail.Artist -> load(ctx, "/music/tracks?artist=${d.a.id}&limit=2000", object : TypeToken<List<MTrack>>() {})
        is MDetail.Playlist -> load(ctx, "/music/playlists/${d.p.id}", object : TypeToken<MPlaylistDetail>() {}).let { l -> Loaded<List<MTrack>>().also { it.data = l.data?.tracks; it.error = l.error } }
        null -> Loaded()
    }
    // Downloaded songs play with no connection at all.
    val offline = Offline.entries.filter { it.kind == "music" && it.done }
    val play: (List<MTrack>, Int, Boolean) -> Unit = { list, i, shuffled ->
        MusicPlayer.play(context, list, i, { p -> ctx?.url(p) ?: "" }, shuffled)
    }

    LazyVerticalGrid(
        GridCells.Adaptive(150.dp),
        contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 56.dp, bottom = 200.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
        modifier = Modifier.fillMaxSize().background(C.Ground),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                when (val d = detail) {
                    null -> {
                        AppHeader("Music", "Feather Music · plays in the background", onBack = onClose)
                        Segmented(listOf("Albums", "Artists", "Playlists", "Offline"), section, { section = it }, Modifier.fillMaxWidth())
                    }
                    else -> {
                        val (title, sub) = when (d) {
                            is MDetail.Album -> d.a.name to listOfNotNull(d.a.artist, d.a.year?.toString()).joinToString(" · ")
                            is MDetail.Artist -> d.a.name to "${d.a.albumCount} albums"
                            is MDetail.Playlist -> d.p.name to if (d.p.smart) "Smart playlist" else "${d.p.trackCount} songs"
                        }
                        AppHeader(title, sub, onBack = { detail = null })
                        if (d is MDetail.Album) {
                            Art(d.a.coverId?.let { ctx?.url("/music/items/$it/thumb?size=preview&v=${d.a.coverThumb ?: 0}") }, Modifier.fillMaxWidth().aspectRatio(1f), radius = 24.dp)
                        }
                        val list = tracks.data.orEmpty()
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            PillButton("Play", Modifier.weight(1f), icon = "play", primary = true, enabled = list.isNotEmpty()) { play(list, 0, false) }
                            PillButton("Shuffle", Modifier.weight(1f), icon = "shuffle", enabled = list.isNotEmpty()) { play(list, list.indices.random(), true) }
                            val all = list.isNotEmpty() && list.all { t -> Offline.find(context, "music", t.id) != null }
                            RoundButton("download", if (all) "Remove download" else "Download", size = 50.dp, dark = all) {
                                list.forEach { t ->
                                    if (all) Offline.remove(context, "music", t.id)
                                    else Offline.add(context, OfflineEntry("music", t.id, t.title, "${t.artist} · ${t.album}", t.name.substringAfterLast('.', "mp3").lowercase(), t.thumb, t.duration))
                                }
                            }
                        }
                    }
                }
                (conn.error ?: tracks.error ?: albums.error)?.let { ErrorNote(it) }
            }
        }
        when {
            detail != null -> itemsIndexed(tracks.data.orEmpty(), key = { i, t -> "t$i-${t.id}" }, span = { _, _ -> GridItemSpan(maxLineSpan) }) { i, t ->
                TrackRow(ctx, t, detail is MDetail.Album) { play(tracks.data!!, i, false) }
            }
            section == 0 -> {
                if (albums.data?.isEmpty() == true) item(span = { GridItemSpan(maxLineSpan) }) { EmptyNote("app-music", "No music yet", "Add a music library in Feather Music on the web.") }
                items(albums.data.orEmpty(), key = { "a${it.id}" }) { a ->
                    Column(Modifier.clickable { detail = MDetail.Album(a) }) {
                        Art(a.coverId?.let { ctx?.url("/music/items/$it/thumb?v=${a.coverThumb ?: 0}") }, Modifier.fillMaxWidth().aspectRatio(1f), radius = 16.dp)
                        T(a.name, size = 14.sp, weight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.padding(top = 6.dp))
                        T(a.artist, size = 12.5.sp, color = C.Muted, maxLines = 1)
                    }
                }
            }
            section == 1 -> items(artists.data.orEmpty(), key = { "r${it.id}" }) { a ->
                Column(Modifier.clickable { detail = MDetail.Artist(a) }, horizontalAlignment = Alignment.CenterHorizontally) {
                    Art(a.coverId?.let { ctx?.url("/music/items/$it/thumb?v=${a.coverThumb ?: 0}") }, Modifier.fillMaxWidth().aspectRatio(1f), radius = 999.dp)
                    T(a.name, size = 13.5.sp, weight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.padding(top = 6.dp))
                }
            }
            section == 2 -> items(playlists.data.orEmpty(), key = { "p${it.id}" }, span = { GridItemSpan(maxLineSpan) }) { p ->
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(C.Surface).clickable { detail = MDetail.Playlist(p) }.padding(12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Box(Modifier.size(44.dp).clip(RoundedCornerShape(12.dp)).background(C.Ink), contentAlignment = Alignment.Center) { LineIcon(if (p.smart) "sparkles" else "list", size = 18.dp, color = Color.White) }
                    Column(Modifier.weight(1f)) {
                        T(p.name, size = 15.sp, weight = FontWeight.SemiBold, maxLines = 1)
                        T(if (p.smart) "Smart playlist" else "${p.trackCount} songs", size = 12.5.sp, color = C.Muted)
                    }
                }
            }
            else -> {
                if (Offline.entries.none { it.kind == "music" }) item(span = { GridItemSpan(maxLineSpan) }) { EmptyNote("download", "Nothing downloaded", "Open an album or playlist and tap the download button to keep it on this phone.") }
                items(Offline.entries.filter { it.kind == "music" }, key = { "o${it.id}" }, span = { GridItemSpan(maxLineSpan) }) { e ->
                    OfflineRow(ctx, e, "music") {
                        val list = offline.map { o -> MTrack(o.id, "${o.id}.${o.ext}", o.title, o.subtitle.substringBefore(" · "), o.subtitle.substringAfter(" · "), null, null, null, o.duration, o.thumb, null, null, o.size) }
                        val i = list.indexOfFirst { it.id == e.id }
                        if (i >= 0) play(list, i, false)
                    }
                }
            }
        }
    }
}

@Composable
private fun TrackRow(ctx: MediaCtx?, t: MTrack, numbered: Boolean, onClick: () -> Unit) {
    val context = LocalContext.current
    val current = MusicPlayer.current?.id == t.id
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(if (current) C.Surface3 else Color.Transparent).clickable(onClick = onClick).padding(horizontal = 8.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (numbered) T(t.trackNo?.toString() ?: "·", size = 13.sp, color = C.Muted, mono = true, modifier = Modifier.width(22.dp))
        else Art(t.thumb?.let { ctx?.url("/music/items/${t.id}/thumb?v=$it") }, Modifier.size(42.dp), radius = 10.dp)
        Column(Modifier.weight(1f)) {
            T(t.title, size = 15.sp, weight = FontWeight.SemiBold, maxLines = 1)
            T(if (numbered) t.artist else "${t.artist} · ${t.album}", size = 12.5.sp, color = C.Muted, maxLines = 1)
        }
        if (Offline.find(context, "music", t.id)?.done == true) LineIcon("download", size = 14.dp, color = C.Muted)
        T(clock(t.duration), size = 12.sp, color = C.Muted, mono = true)
    }
}

@Composable
fun OfflineRow(ctx: MediaCtx?, e: OfflineEntry, kind: String, onPlay: () -> Unit) {
    val context = LocalContext.current
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(C.Surface).clickable(enabled = e.done, onClick = onPlay).padding(10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Art(e.thumb?.let { ctx?.url("/$kind/items/${e.id}/thumb?v=$it") }, Modifier.size(if (kind == "movies") 56.dp else 44.dp), radius = 10.dp)
        Column(Modifier.weight(1f)) {
            T(e.title, size = 15.sp, weight = FontWeight.SemiBold, maxLines = 1)
            T(
                when {
                    e.error != null -> e.error!!
                    e.done -> "${e.subtitle} · ${dev.featheros.client.ui.v3.formatBytes(e.size, 1)}"
                    else -> "Waiting to download · ${e.subtitle}"
                },
                size = 12.5.sp,
                color = if (e.error != null) C.Bad else C.Muted,
                maxLines = 1,
            )
        }
        RoundButton("trash", "Remove from this phone", size = 36.dp) { Offline.remove(context, kind, e.id) }
    }
}

/** The song bar above the tab bar; tap it for the full player. */
@Composable
fun MiniPlayer(ctx: MediaCtx?, modifier: Modifier = Modifier, onOpen: () -> Unit) {
    val t = MusicPlayer.current ?: return
    val f = if (MusicPlayer.duration > 0) (MusicPlayer.position / MusicPlayer.duration).toFloat() else 0f
    Column(
        modifier
            .padding(horizontal = 16.dp)
            .fillMaxWidth()
            .shadow(14.dp, RoundedCornerShape(22.dp), ambientColor = Color(0x33171716), spotColor = Color(0x33171716))
            .clip(RoundedCornerShape(22.dp))
            .background(C.Ink)
            .clickable(onClick = onOpen),
    ) {
        Row(Modifier.padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Art(t.thumb?.let { ctx?.url("/music/items/${t.id}/thumb?v=$it") }, Modifier.size(44.dp), radius = 12.dp)
            Column(Modifier.weight(1f)) {
                T(t.title, size = 14.sp, weight = FontWeight.SemiBold, color = Color.White, maxLines = 1)
                T(t.artist, size = 12.sp, color = C.OnInkMuted, maxLines = 1)
            }
            Box(Modifier.size(40.dp).clip(CircleShape).background(Color.White).clickable { MusicPlayer.toggle() }, contentAlignment = Alignment.Center) {
                LineIcon(if (MusicPlayer.playing) "pause" else "play", size = 18.dp, color = Color.Black)
            }
            Box(Modifier.size(36.dp).clip(CircleShape).clickable { MusicPlayer.next() }, contentAlignment = Alignment.Center) {
                LineIcon("chevronRight", size = 20.dp, color = Color.White)
            }
        }
        Box(Modifier.fillMaxWidth().height(2.dp).background(C.Ink3)) { Box(Modifier.fillMaxWidth(f.coerceIn(0f, 1f)).fillMaxHeight().background(Color.White)) }
    }
}

/** Full-screen now playing. */
@Composable
fun NowPlaying(ctx: MediaCtx?, onClose: () -> Unit) {
    val t = MusicPlayer.current
    BackHandler(onBack = onClose)
    if (t == null) {
        onClose()
        return
    }
    Column(
        Modifier.fillMaxSize().background(C.Ink).statusBarsPadding().navigationBarsPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(40.dp).clip(CircleShape).clickable(onClick = onClose), contentAlignment = Alignment.Center) { LineIcon("chevronDown", size = 22.dp, color = Color.White) }
            T("Now playing", size = 14.sp, weight = FontWeight.SemiBold, color = C.OnInkMuted, modifier = Modifier.weight(1f).padding(start = 8.dp))
            T("${MusicPlayer.index + 1} of ${MusicPlayer.queue.size}", size = 13.sp, color = C.OnInkMuted, mono = true)
        }
        Spacer(Modifier.height(8.dp))
        Art(t.thumb?.let { ctx?.url("/music/items/${t.id}/thumb?size=preview&v=$it") }, Modifier.fillMaxWidth().aspectRatio(1f), radius = 28.dp)
        Column {
            T(t.title, size = 24.sp, weight = FontWeight.SemiBold, color = Color.White, maxLines = 2)
            T("${t.artist} · ${t.album}", size = 15.sp, color = C.OnInkMuted, maxLines = 1)
        }
        var width by remember { mutableIntStateOf(1) }
        val f = if (MusicPlayer.duration > 0) (MusicPlayer.position / MusicPlayer.duration).toFloat() else 0f
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(
                Modifier.fillMaxWidth().height(24.dp)
                    .onSizeChanged { width = it.width }
                    .pointerInput(MusicPlayer.duration) { detectTapGestures { o -> MusicPlayer.seek(MusicPlayer.duration * (o.x / width).coerceIn(0f, 1f)) } },
                contentAlignment = Alignment.CenterStart,
            ) {
                Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(C.Ink3)) { Box(Modifier.fillMaxWidth(f.coerceIn(0f, 1f)).fillMaxHeight().background(Color.White)) }
            }
            Row {
                T(clock(MusicPlayer.position), size = 12.sp, color = C.OnInkMuted, mono = true, modifier = Modifier.weight(1f))
                T(clock(MusicPlayer.duration), size = 12.sp, color = C.OnInkMuted, mono = true)
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly, verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clip(CircleShape).clickable { MusicPlayer.shuffleOn(!MusicPlayer.shuffle) }, contentAlignment = Alignment.Center) {
                LineIcon("shuffle", size = 22.dp, color = if (MusicPlayer.shuffle) Color.White else C.OnInkMuted)
            }
            Box(Modifier.size(56.dp).clip(CircleShape).clickable { MusicPlayer.previous() }, contentAlignment = Alignment.Center) { LineIcon("chevronLeft", size = 30.dp, color = Color.White) }
            Box(Modifier.size(76.dp).clip(CircleShape).background(Color.White).clickable { MusicPlayer.toggle() }, contentAlignment = Alignment.Center) {
                LineIcon(if (MusicPlayer.playing) "pause" else "play", size = 30.dp, color = Color.Black)
            }
            Box(Modifier.size(56.dp).clip(CircleShape).clickable { MusicPlayer.next() }, contentAlignment = Alignment.Center) { LineIcon("chevronRight", size = 30.dp, color = Color.White) }
            // Handoff: continue this queue, at this second, on another device.
            val handScope = androidx.compose.runtime.rememberCoroutineScope()
            var handed by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
            Box(
                Modifier.size(48.dp).clip(CircleShape).semantics { contentDescription = "Continue on another device" }.clickable {
                    val c = ctx ?: return@clickable
                    handScope.launch {
                        val ok = dev.featheros.client.ui.v3.Together.putHandoff(
                            c.baseUrl, c.deviceToken, "music",
                            mapOf("tracks" to MusicPlayer.queue.take(200), "index" to MusicPlayer.index.coerceAtMost(199), "position" to MusicPlayer.position),
                        )
                        if (ok) { MusicPlayer.pause(); handed = true }
                    }
                },
                contentAlignment = Alignment.Center,
            ) { LineIcon(if (handed) "check" else "send", size = 22.dp, color = if (handed) Color.White else C.OnInkMuted) }
        }
    }
}
