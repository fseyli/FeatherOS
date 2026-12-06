package dev.featheros.client.ui.v3.media

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import com.google.gson.reflect.TypeToken
import dev.featheros.client.network.GAlbum
import dev.featheros.client.network.GBucket
import dev.featheros.client.network.GItem
import dev.featheros.client.network.GPage
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.ui.v3.LineIcon
import dev.featheros.client.ui.v3.PageTitle
import dev.featheros.client.ui.v3.Segmented
import dev.featheros.client.ui.v3.ServerState
import dev.featheros.client.ui.v3.T
import kotlinx.coroutines.launch
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale
import java.util.TimeZone

private val UTC = TimeZone.getTimeZone("UTC")
private fun monthLabel(year: Int, month: Int): String {
    val c = Calendar.getInstance(UTC).apply { clear(); set(year, month - 1, 1) }
    return SimpleDateFormat("MMMM yyyy", Locale.getDefault()).apply { timeZone = UTC }.format(c.time)
}
private fun dayLabel(epoch: Long): String = SimpleDateFormat("EEE d MMM yyyy · HH:mm", Locale.getDefault()).apply { timeZone = UTC }.format(Date(epoch * 1000))

/** Photos tab: the server's Feather Gallery plus this phone's camera backup. */
@Composable
fun GalleryScreen(store: TokenStore, state: ServerState, backup: @Composable (header: @Composable () -> Unit) -> Unit) {
    val conn = rememberMedia(store, state)
    var section by remember { mutableIntStateOf(0) }
    val header: @Composable () -> Unit = {
        Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
            PageTitle("Photos")
            Segmented(listOf("Library", "Favourites", "Albums", "Backup"), section, { section = it }, Modifier.fillMaxWidth())
        }
    }
    when (section) {
        3 -> backup(header)
        else -> Library(conn, section, header)
    }
}

@Composable
private fun Library(conn: MediaConn, section: Int, header: @Composable () -> Unit) {
    val ctx = conn.ctx
    val items = remember(section) { mutableStateListOf<GItem>() }
    var album by remember(section) { mutableStateOf<GAlbum?>(null) }
    var open by remember { mutableStateOf<Int?>(null) }
    var loading by remember(section) { mutableStateOf(false) }
    var done by remember(section, album) { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val buckets = load(ctx, if (section == 0) "/gallery/timeline" else null, object : TypeToken<List<GBucket>>() {})
    val albums = load(ctx, if (section == 2) "/gallery/albums" else null, object : TypeToken<List<GAlbum>>() {})
    var monthsLoaded by remember(section) { mutableIntStateOf(0) }

    // Pages: the timeline one month at a time; favourites and albums 300 at a time.
    suspend fun more() {
        if (ctx == null || loading || done) return
        loading = true
        runCatching {
            when {
                section == 0 -> {
                    val b = buckets.data?.getOrNull(monthsLoaded)
                    if (b == null) {
                        done = buckets.data != null
                    } else {
                        items += ctx.get("/gallery/browse?year=${b.year}&month=${b.month}&limit=1000", object : TypeToken<GPage>() {}).items
                        monthsLoaded++
                    }
                }
                section == 1 || album != null -> {
                    val q = if (album != null) "album=${album!!.id}" else "view=favorites"
                    val p = ctx.get("/gallery/browse?$q&offset=${items.size}&limit=300", object : TypeToken<GPage>() {})
                    items += p.items
                    if (p.nextOffset == null) done = true
                }
                else -> done = true
            }
        }.onFailure { error = it.message }
        loading = false
    }
    LaunchedEffect(ctx, section, buckets.data, album) {
        items.clear()
        monthsLoaded = 0
        done = false
        more()
        if (section == 0) more()
    }

    val grid = rememberLazyGridState()
    val nearEnd by remember { derivedStateOf { grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 } }
    LaunchedEffect(nearEnd, items.size) {
        if (nearEnd > grid.layoutInfo.totalItemsCount - 30) more()
    }
    BackHandler(enabled = album != null && open == null) { album = null }

    LazyVerticalGrid(
        GridCells.Adaptive(108.dp),
        state = grid,
        contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 62.dp, bottom = 130.dp),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
        modifier = Modifier.fillMaxSize(),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            Column(Modifier.padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                header()
                (conn.error ?: error)?.let { ErrorNote(it) }
                if (album != null) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        RoundButton("arrowLeft", "Albums", size = 36.dp) { album = null }
                        Column { T(album!!.name, size = 19.sp, weight = FontWeight.SemiBold); T("${album!!.count} items", size = 12.5.sp, color = C.Muted) }
                    }
                }
            }
        }
        if (section == 2 && album == null) {
            val list = albums.data
            if (list != null && list.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { EmptyNote("album", "No albums yet", "Albums you make or that are shared with you in Feather Gallery show here.") }
            items(list.orEmpty(), key = { "a${it.id}" }, span = { GridItemSpan(if (maxLineSpan >= 4) 2 else maxOf(1, maxLineSpan / 2)) }) { a ->
                Column(Modifier.padding(4.dp).clickable { album = a }) {
                    Art(a.coverItemId?.let { id -> ctx?.url("/gallery/items/$id/thumb?v=${a.coverThumb ?: 0}") }, Modifier.fillMaxWidth().aspectRatio(1f), radius = 16.dp)
                    T(a.name, size = 14.sp, weight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.padding(top = 6.dp))
                    T(if (a.role == "owner") "${a.count} items" else "${a.count} items · ${a.ownerName}", size = 12.sp, color = C.Muted, maxLines = 1)
                }
            }
        } else {
            if (items.isEmpty() && done && ctx != null) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    EmptyNote("image", if (section == 1) "No favourites yet" else "No photos yet", if (section == 1) "Tap the heart on a photo to keep it here." else "Turn on camera backup, or add a library in Feather Gallery on the web.")
                }
            }
            var lastKey = ""
            items.forEachIndexed { i, it ->
                val key = it.takenAt?.let { t -> Calendar.getInstance(UTC).apply { timeInMillis = t * 1000 }.let { c -> "${c.get(Calendar.YEAR)}-${c.get(Calendar.MONTH) + 1}" } } ?: "none"
                if (section == 0 && key != lastKey) {
                    lastKey = key
                    item(key = "h$key", span = { GridItemSpan(maxLineSpan) }) {
                        val (y, m) = key.split('-').let { p -> (p.getOrNull(0)?.toIntOrNull() ?: 0) to (p.getOrNull(1)?.toIntOrNull() ?: 0) }
                        T(if (key == "none") "No date" else monthLabel(y, m), size = 17.sp, weight = FontWeight.SemiBold, modifier = Modifier.padding(top = 14.dp, bottom = 6.dp))
                    }
                }
                item(key = it.id) { Cell(ctx, it) { open = i } }
            }
        }
    }
    open?.let { start -> if (ctx != null) Viewer(ctx, items, start, onClose = { open = null }, onChanged = { i, v -> items[i] = v }) }
}

@Composable
private fun Cell(ctx: MediaCtx?, it: GItem, onClick: () -> Unit) {
    Box(Modifier.aspectRatio(1f).clip(RoundedCornerShape(6.dp)).background(C.Surface3).clickable(onClick = onClick)) {
        if (ctx != null && it.thumb != null) AsyncImage(ctx.url("/gallery/items/${it.id}/thumb?v=${it.thumb}"), null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
        if (it.mediaType == "video") {
            Row(Modifier.align(Alignment.TopEnd).padding(5.dp).clip(CircleShape).background(Color(0x99000000)).padding(horizontal = 6.dp, vertical = 1.dp)) {
                T("▶ ${clock(it.duration)}", size = 10.5.sp, color = Color.White, mono = true)
            }
        }
        if (it.favorite) LineIcon("heart", Modifier.align(Alignment.BottomStart).padding(5.dp), size = 14.dp, color = Color.White)
    }
}

@Composable
private fun Viewer(ctx: MediaCtx, items: List<GItem>, start: Int, onClose: () -> Unit, onChanged: (Int, GItem) -> Unit) {
    val pager = rememberPagerState(initialPage = start) { items.size }
    var zoom by remember { mutableFloatStateOf(1f) }
    var pan by remember { mutableStateOf(Offset.Zero) }
    var chrome by remember { mutableStateOf(true) }
    val scope = rememberCoroutineScope()
    BackHandler(onBack = onClose)
    FullScreen()
    LaunchedEffect(pager.currentPage) { zoom = 1f; pan = Offset.Zero }
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        HorizontalPager(pager, userScrollEnabled = zoom == 1f, beyondViewportPageCount = 1, modifier = Modifier.fillMaxSize()) { page ->
            val it = items[page]
            if (it.mediaType == "video") {
                if (page == pager.currentPage) VideoView(ctx.url("/gallery/items/${it.id}/file"), Modifier.fillMaxSize())
                else AsyncImage(ctx.url("/gallery/items/${it.id}/thumb?size=preview&v=${it.thumb ?: 0}"), null, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
            } else {
                AsyncImage(
                    ctx.url("/gallery/items/${it.id}/thumb?size=preview&v=${it.thumb ?: 0}"),
                    it.name,
                    contentScale = ContentScale.Fit,
                    modifier = Modifier
                        .fillMaxSize()
                        .pointerInput(page) {
                            detectTapGestures(
                                onTap = { chrome = !chrome },
                                onDoubleTap = { zoom = if (zoom > 1f) 1f else 2.5f; pan = Offset.Zero },
                            )
                        }
                        .pointerInput(page, zoom) {
                            if (zoom > 1f) detectDragGestures { change, drag -> change.consume(); pan += drag }
                        }
                        .graphicsLayer {
                            if (page == pager.currentPage) {
                                scaleX = zoom; scaleY = zoom; translationX = pan.x; translationY = pan.y
                            }
                        },
                )
            }
        }
        val cur = items.getOrNull(pager.currentPage)
        if (chrome && cur != null) {
            Row(
                Modifier.fillMaxWidth().background(Color(0x66000000)).statusBarsPadding().padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Box(Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onClose), contentAlignment = Alignment.Center) { LineIcon("arrowLeft", size = 20.dp, color = Color.White) }
                Column(Modifier.weight(1f)) {
                    T(cur.takenAt?.let { dayLabel(it) } ?: cur.name, size = 14.sp, weight = FontWeight.SemiBold, color = Color.White, maxLines = 1)
                    T(listOfNotNull(cur.place, "${pager.currentPage + 1} of ${items.size}").joinToString(" · "), size = 12.sp, color = Color(0xB3FFFFFF), maxLines = 1)
                }
                Box(
                    Modifier.size(36.dp).clip(CircleShape).clickable {
                        val next = !cur.favorite
                        onChanged(pager.currentPage, cur.copy(favorite = next))
                        scope.launch { runCatching { ctx.send("POST", "/gallery/bulk", mapOf("ids" to listOf(cur.id), "action" to "favorite", "value" to next)) } }
                    },
                    contentAlignment = Alignment.Center,
                ) { LineIcon("heart", size = 20.dp, color = if (cur.favorite) Color(0xFFFF6B81) else Color.White) }
            }
        }
    }
}
