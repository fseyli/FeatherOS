package dev.featheros.client.ui.v3.media

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import com.google.gson.reflect.TypeToken
import dev.featheros.client.media.Offline
import dev.featheros.client.media.OfflineEntry
import dev.featheros.client.network.VCard
import dev.featheros.client.network.VDetails
import dev.featheros.client.network.VHome
import dev.featheros.client.network.VShow
import dev.featheros.client.network.VShowDetail
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.ui.v3.PillButton
import dev.featheros.client.ui.v3.Segmented
import dev.featheros.client.ui.v3.ServerState
import dev.featheros.client.ui.v3.T

@Composable
fun MoviesScreen(store: TokenStore, state: ServerState, onClose: () -> Unit) {
    val conn = rememberMedia(store, state)
    val ctx = conn.ctx
    val context = LocalContext.current
    Offline.load(context)
    var section by remember { mutableIntStateOf(0) }
    var show by remember { mutableStateOf<VShow?>(null) }
    var details by remember { mutableStateOf<Long?>(null) }
    var playing by remember { mutableStateOf<Long?>(null) }
    var joinRoom by remember { mutableStateOf<String?>(null) }
    var refresh by remember { mutableIntStateOf(0) }

    playing?.let { id ->
        MoviePlayer(ctx, id, onClose = { playing = null; joinRoom = null; refresh++ }, onNext = { playing = it }, room = joinRoom)
        return
    }
    details?.let { id ->
        DetailsView(ctx, id, refresh, onBack = { details = null }, onPlay = { playing = it })
        return
    }
    BackHandler { if (show != null) show = null else onClose() }

    val home = load(ctx, if (section == 0) "/movies/home" else null, object : TypeToken<VHome>() {}, refresh)
    val movies = load(ctx, if (section == 1) "/movies/browse?kind=movie&sort=title" else null, object : TypeToken<List<VCard>>() {}, refresh)
    val shows = load(ctx, if (section == 2 && show == null) "/movies/shows" else null, object : TypeToken<List<VShow>>() {}, refresh)
    val showData = load(ctx, show?.let { "/movies/shows/${it.id}" }, object : TypeToken<VShowDetail>() {}, refresh)

    LazyVerticalGrid(
        GridCells.Adaptive(if (show != null) 260.dp else 100.dp),
        contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 56.dp, bottom = 200.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
        modifier = Modifier.fillMaxSize().background(C.Ground),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                if (show != null) AppHeader(show!!.title, "${show!!.episodes} episodes · ${show!!.episodes - show!!.watched} unwatched", onBack = { show = null })
                else {
                    AppHeader("Movies", "Feather Movies · resumes on any device", onBack = onClose)
                    Segmented(listOf("Home", "Movies", "Shows", "Offline"), section, { section = it }, Modifier.fillMaxWidth())
                    // Watch together: join someone's room with the code they share.
                    var code by remember { mutableStateOf("") }
                    var joinError by remember { mutableStateOf<String?>(null) }
                    val joinScope = androidx.compose.runtime.rememberCoroutineScope()
                    androidx.compose.foundation.layout.Row(verticalAlignment = androidx.compose.ui.Alignment.Bottom, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(10.dp)) {
                        dev.featheros.client.ui.v3.Field("Watch together: join with a code", code, { code = it.uppercase().take(6) }, Modifier.weight(1f), placeholder = "ABC123", mono = true)
                        dev.featheros.client.ui.v3.PillButton("Join", small = true, enabled = code.length == 6 && ctx != null) {
                            val c = ctx ?: return@PillButton
                            joinScope.launch {
                                val item = roomItem(c, code)
                                if (item == null) joinError = "No one is watching with that code" else { joinError = null; joinRoom = code; playing = item }
                            }
                        }
                    }
                    joinError?.let { dev.featheros.client.ui.v3.T(it, size = 13.sp, color = dev.featheros.client.ui.theme.FeatherColors.Bad) }
                }
                (conn.error ?: home.error ?: movies.error)?.let { ErrorNote(it) }
            }
        }
        when {
            show != null -> showData.data?.seasons?.forEach { s ->
                item(key = "s${s.season}", span = { GridItemSpan(maxLineSpan) }) { T(if (s.season == 0) "Specials" else "Season ${s.season}", size = 18.sp, weight = FontWeight.SemiBold, modifier = Modifier.padding(top = 6.dp)) }
                items(s.episodes, key = { "e${it.id}" }) { e -> Wide(ctx, e) { details = e.id } }
            }
            section == 0 -> {
                val h = home.data
                if (h != null && h.continueWatching.isEmpty() && h.nextUp.isEmpty() && h.recentMovies.isEmpty() && h.recentEpisodes.isEmpty()) {
                    item(span = { GridItemSpan(maxLineSpan) }) { EmptyNote("app-movies", "No movies yet", "Add a video library in Feather Movies on the web.") }
                }
                listOf("Continue watching" to h?.continueWatching, "Next up" to h?.nextUp, "Recently added" to h?.recentMovies, "New episodes" to h?.recentEpisodes).forEach { (title, list) ->
                    if (!list.isNullOrEmpty()) item(key = title, span = { GridItemSpan(maxLineSpan) }) {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            T(title, size = 18.sp, weight = FontWeight.SemiBold)
                            LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                items(list, key = { it.id }) { c ->
                                    if (c.kind == "episode") Wide(ctx, c, Modifier.width(240.dp)) { details = c.id }
                                    else Poster(ctx, c, Modifier.width(128.dp)) { details = c.id }
                                }
                            }
                        }
                    }
                }
            }
            section == 1 -> items(movies.data.orEmpty(), key = { "m${it.id}" }) { c -> Poster(ctx, c) { details = c.id } }
            section == 2 -> items(shows.data.orEmpty(), key = { "h${it.id}" }) { s ->
                Column(Modifier.clickable { show = s }) {
                    Art(if (s.hasPoster) ctx?.url("/movies/shows/${s.id}/art/poster") else null, Modifier.fillMaxWidth().aspectRatio(2f / 3f), placeholder = s.title)
                    T(s.title, size = 13.5.sp, weight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.padding(top = 6.dp))
                    T("${s.episodes - s.watched} unwatched", size = 12.sp, color = C.Muted)
                }
            }
            else -> {
                val list = Offline.entries.filter { it.kind == "movies" }
                if (list.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { EmptyNote("download", "Nothing downloaded", "Open a movie or episode and tap Download to watch it without a connection.") }
                items(list, key = { "o${it.id}" }, span = { GridItemSpan(maxLineSpan) }) { e -> OfflineRow(ctx, e, "movies") { playing = e.id } }
            }
        }
    }
}

@Composable
private fun Poster(ctx: MediaCtx?, c: VCard, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Column(modifier.clickable(onClick = onClick)) {
        Box {
            Art(c.thumb?.let { ctx?.url("/movies/items/${c.id}/thumb?v=$it") }, Modifier.fillMaxWidth().aspectRatio(2f / 3f), placeholder = c.title)
            Progress(c, Modifier.align(Alignment.BottomCenter))
        }
        T(c.title, size = 13.5.sp, weight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.padding(top = 6.dp))
        T(c.year?.toString() ?: "", size = 12.sp, color = C.Muted)
    }
}

@Composable
private fun Wide(ctx: MediaCtx?, c: VCard, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val art = c.thumb?.let { ctx?.url("/movies/items/${c.id}/thumb?v=$it") } ?: c.showId?.let { ctx?.url("/movies/shows/$it/art/backdrop") }
    Column(modifier.clickable(onClick = onClick)) {
        Box {
            Art(art, Modifier.fillMaxWidth().aspectRatio(16f / 9f), placeholder = c.title)
            Box(Modifier.padding(8.dp).clip(CircleShape).background(Color(0x99000000)).padding(horizontal = 8.dp, vertical = 2.dp)) {
                T("S${c.season ?: 0} · E${c.episode ?: 0}", size = 11.sp, color = Color.White, mono = true)
            }
            Progress(c, Modifier.align(Alignment.BottomCenter))
        }
        T(c.title, size = 14.sp, weight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.padding(top = 6.dp))
        T(listOfNotNull(c.showTitle, c.duration?.let { runtime(it) }).joinToString(" · "), size = 12.sp, color = C.Muted, maxLines = 1)
    }
}

@Composable
private fun Progress(c: VCard, modifier: Modifier) {
    val d = c.duration ?: return
    if (c.position <= 0 || c.completed || d <= 0) return
    Box(modifier.fillMaxWidth().padding(8.dp).height(4.dp).clip(CircleShape).background(Color(0x66FFFFFF))) {
        Box(Modifier.fillMaxWidth((c.position / d).toFloat().coerceIn(0f, 1f)).fillMaxHeight().background(Color.White))
    }
}

@Composable
private fun DetailsView(ctx: MediaCtx?, id: Long, refresh: Int, onBack: () -> Unit, onPlay: (Long) -> Unit) {
    val context = LocalContext.current
    val d = load(ctx, "/movies/details/$id", object : TypeToken<VDetails>() {}, refresh)
    BackHandler(onBack = onBack)
    val item = d.data?.item
    val off = Offline.entries.firstOrNull { it.kind == "movies" && it.id == id }
    androidx.compose.foundation.lazy.LazyColumn(Modifier.fillMaxSize().background(C.Ground), contentPadding = PaddingValues(bottom = 200.dp)) {
        item {
            Box {
                Art(
                    when {
                        d.data?.backdrop == true -> ctx?.url("/movies/details/$id/art/backdrop")
                        item?.thumb != null -> ctx?.url("/movies/items/$id/thumb?size=preview&v=${item.thumb}")
                        else -> null
                    },
                    Modifier.fillMaxWidth().aspectRatio(16f / 10f),
                    radius = 0.dp,
                )
                Box(Modifier.padding(top = 48.dp, start = 16.dp)) { RoundButton("arrowLeft", "Back", size = 40.dp, onClick = onBack) }
            }
        }
        item {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                d.error?.let { ErrorNote(it) }
                if (item != null) {
                    if (item.kind == "episode") T("${item.showTitle} · S${item.season} · E${item.episode}", size = 13.sp, color = C.Muted, maxLines = 1)
                    T(item.title, size = 26.sp, weight = FontWeight.SemiBold, maxLines = 2)
                    T(listOfNotNull(item.year?.toString(), item.duration?.let { runtime(it) }).joinToString(" · "), size = 13.5.sp, color = C.Muted)
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        val resume = !item.completed && item.position > 30
                        PillButton(if (resume) "Resume ${clock(item.position)}" else "Play", Modifier.weight(1f), icon = "play", primary = true) { onPlay(id) }
                        PillButton(
                            when {
                                off == null -> "Download"
                                off.done -> "Downloaded"
                                off.error != null -> "Retry"
                                else -> "Waiting…"
                            },
                            icon = "download",
                        ) {
                            if (off?.done == true) Offline.remove(context, "movies", id)
                            else Offline.add(context, OfflineEntry("movies", id, item.title, if (item.kind == "episode") "${item.showTitle} · S${item.season}E${item.episode}" else item.year?.toString() ?: "Movie", "video", item.thumb, item.duration))
                        }
                    }
                    if (off?.done == true) T("Saved on this phone. Tap Downloaded to remove it.", size = 12.5.sp, color = C.Muted)
                    d.data?.tagline?.let { T(it, size = 15.sp, weight = FontWeight.Medium) }
                    (d.data?.plot ?: item.plot)?.let { T(it, size = 14.5.sp, color = C.Body) }
                    d.data?.director?.let { T("Directed by $it", size = 13.sp, color = C.Muted) }
                    d.data?.cast?.takeIf { it.isNotEmpty() }?.let { T("With ${it.take(6).joinToString(", ")}", size = 13.sp, color = C.Muted) }
                }
            }
        }
    }
}
