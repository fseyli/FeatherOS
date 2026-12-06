package dev.featheros.client.ui.v3

import android.Manifest
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.FileProvider
import androidx.work.WorkInfo
import androidx.work.WorkManager
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.FileEntry
import dev.featheros.client.network.PeerTransfer
import dev.featheros.client.network.RouteKind
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import dev.featheros.client.workers.MediaBackupWorker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

private fun initials(name: String): String {
    val parts = name.split(Regex("(?=[A-Z])|[._\\-\\s]+")).filter { it.isNotBlank() }
    return (if (parts.size > 1) "${parts[0][0]}${parts[1][0]}" else name.take(2)).uppercase()
}

/** Your profile picture from the server (set on the web), or your initials. */
@Composable
private fun Avatar(name: String, store: TokenStore? = null, state: ServerState? = null) {
    val context = LocalContext.current
    var picture by remember { mutableStateOf<String?>(null) }
    val url = state?.endpoint?.url.orEmpty()
    LaunchedEffect(url, state?.online) {
        val token = store?.loadToken() ?: return@LaunchedEffect
        if (state?.online != true || url.isBlank()) return@LaunchedEffect
        runCatching { dev.featheros.client.ui.v3.media.mediaApi.profile(url, token) }.onSuccess { p ->
            picture = if (p.avatarVersion > 0) "${url.trimEnd('/')}/api/auth/avatar/${p.id}?v=${p.avatarVersion}" else null
        }
    }
    Box(
        Modifier.size(46.dp).clip(CircleShape).background(Color.White).padding(3.dp).clip(CircleShape).background(C.Ink),
        contentAlignment = Alignment.Center,
    ) {
        T(initials(name), size = 14.sp, weight = FontWeight.SemiBold, color = Color.White)
        val token = store?.loadToken()
        if (picture != null && token != null) {
            coil.compose.AsyncImage(
                coil.request.ImageRequest.Builder(context).data(picture).addHeader("Authorization", "Bearer $token").crossfade(true).build(),
                null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.matchParentSize().clip(CircleShape),
            )
        }
    }
}

@Composable
private fun OfflineNote(state: ServerState) {
    if (state.online) return
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(C.BadSoft).padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        LineIcon("alert", size = 18.dp, color = C.Bad)
        T(state.error ?: "Connecting…", size = 13.5.sp, color = C.Bad)
    }
}

// ---------------------------------------------------------------------------
// M2 Home
// ---------------------------------------------------------------------------

@Composable
fun HomeScreen(store: TokenStore, api: FeatherApiClient, state: ServerState, onTab: (Tab) -> Unit, onOpen: (String) -> Unit = {}) {
    val context = LocalContext.current
    val profile = store.getProfile()
    val user = store.getText("username") ?: profile.deviceName
    val s = state.snap
    ScreenColumn {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                T("${greeting()}, $user", size = 15.sp, color = C.Muted, maxLines = 1)
                PageTitle(s?.host?.hostname ?: profile.serverName)
            }
            Avatar(user, store, state)
        }
        OfflineNote(state)
        val security = state.trust?.items?.firstOrNull { it.id == "security" }
        if (security != null && security.state != "ok" && Regex("2fa|two-factor|totp", RegexOption.IGNORE_CASE).containsMatchIn(security.detail)) {
            Row(
                Modifier.fillMaxWidth().clip(CircleShape).background(C.WarnSoft).padding(start = 16.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                LineIcon("alert", size = 18.dp, color = C.WarnInk)
                T("Two-factor sign-in is off", size = 14.sp, weight = FontWeight.SemiBold, color = C.WarnInk, modifier = Modifier.weight(1f))
                PillButton("Turn on", small = true) { openUrl(context, "${state.endpoint.url}/#/settings") }
            }
        }
        InkCard(Modifier.fillMaxWidth(), radius = 28.dp, padding = androidx.compose.foundation.layout.PaddingValues(18.dp)) {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    StatusPill(if (state.online) "Online · ${routeLabel(state.endpoint.routeKind)}" else "Offline", if (state.online) "ink" else "bad")
                    Spacer(Modifier.weight(1f))
                    T(s?.let { "Up ${formatUptime(it.host.uptimeSecs)}" } ?: "", size = 14.sp, color = C.OnInkMuted)
                }
                T(primaryIp(s) ?: state.endpoint.url.substringAfter("://").substringBefore('/'), size = 26.sp, color = Color.White, mono = true)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    val mem = s?.memory
                    MiniStat("CPU", s?.let { "${it.cpu.usage.toInt()}" } ?: "—", "%", Modifier.weight(1f))
                    MiniStat("Memory", mem?.takeIf { it.total > 0 }?.let { "${(it.used * 100 / it.total)}" } ?: "—", "%", Modifier.weight(1f))
                    MiniStat("Temp", s?.cpu?.temperature?.let { "${it.toInt()}" } ?: "—", "°C", Modifier.weight(1f))
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            val disks = s?.disks?.filterNot { it.mountPoint.startsWith("/boot") }.orEmpty()
            val free = disks.sumOf { it.available }
            val total = disks.sumOf { it.total }
            InkCard(Modifier.weight(1f), radius = 24.dp) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row { T("Storage", size = 14.sp, color = C.OnInkMuted, modifier = Modifier.weight(1f)); LineIcon("disk", size = 18.dp, color = C.OnInkMuted) }
                    StatNumber(formatBytes(free).substringBefore(' '), formatBytes(free).substringAfter(' ') + " free", size = 28.sp)
                    Bar(if (total > 0) (total - free).toFloat() / total else 0f)
                }
            }
            InkCard(Modifier.weight(1f), radius = 24.dp) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row { T("Network", size = 14.sp, color = C.OnInkMuted, modifier = Modifier.weight(1f)); LineIcon("globe", size = 18.dp, color = C.OnInkMuted) }
                    val (rx, rxU) = formatRate(s?.network?.rxBps ?: 0)
                    val (tx, txU) = formatRate(s?.network?.txBps ?: 0)
                    Row(verticalAlignment = Alignment.CenterVertically) { LineIcon("download", size = 15.dp, color = Color.White); Spacer(Modifier.width(4.dp)); StatNumber(rx, rxU, size = 20.sp) }
                    Row(verticalAlignment = Alignment.CenterVertically) { LineIcon("upload", size = 15.dp, color = Color.White); Spacer(Modifier.width(4.dp)); StatNumber(tx, txU, size = 20.sp) }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            listOf(Triple("Photos", "app-gallery", "photos"), Triple("Music", "app-music", "music"), Triple("Movies", "app-movies", "movies")).forEach { (label, icon, key) ->
                Column(
                    Modifier.weight(1f).clip(RoundedCornerShape(22.dp)).background(C.Surface).border(1.dp, C.Line.copy(alpha = 0.6f), RoundedCornerShape(22.dp)).pressable({ onOpen(key) }).padding(vertical = 14.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Box(Modifier.size(48.dp).clip(RoundedCornerShape(15.dp)).background(Color(0xFF111111)).border(1.dp, C.Line, RoundedCornerShape(15.dp)), contentAlignment = Alignment.Center) { LineIcon(icon, size = 24.dp, color = Color.White) }
                    T(label, size = 13.5.sp, weight = FontWeight.SemiBold)
                }
            }
        }
        ClipboardCard(store, state)
        Card(Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    T("Apps", size = 18.sp, weight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    val running = state.containers.count { it.state == "running" }
                    T("$running running", size = 13.5.sp, color = C.Muted)
                }
                val apps = state.containers.mapNotNull { it.project ?: it.name.trimStart('/') }.distinct().take(8)
                if (apps.isEmpty()) {
                    T(if (state.online) "No apps yet." else "Apps appear when the server is reachable.", size = 13.5.sp, color = C.Muted)
                }
                apps.chunked(4).forEach { row ->
                    Row(Modifier.fillMaxWidth()) {
                        row.forEach { name ->
                            Column(
                                Modifier.weight(1f).clickable { openUrl(context, "${state.endpoint.url}/#/containers/$name") },
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Box(Modifier.size(54.dp).clip(RoundedCornerShape(17.dp)).background(Color(0xFF111111)).border(1.dp, C.Line, RoundedCornerShape(17.dp)), contentAlignment = Alignment.Center) {
                                    T(name.take(1).uppercase(), size = 20.sp, weight = FontWeight.SemiBold, color = Color.White)
                                }
                                T(name.replace('-', ' ').replaceFirstChar { it.uppercase() }, size = 12.5.sp, color = C.Body, maxLines = 1)
                            }
                        }
                        repeat(4 - row.size) { Spacer(Modifier.weight(1f)) }
                    }
                }
            }
        }
    }
}

@Composable
private fun MiniStat(label: String, value: String, unit: String, modifier: Modifier) {
    Column(modifier.clip(RoundedCornerShape(18.dp)).background(C.Ink2).padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        T(label, size = 13.sp, color = C.OnInkMuted)
        StatNumber(value, unit, size = 22.sp)
    }
}

// ---------------------------------------------------------------------------
// M3 Files
// ---------------------------------------------------------------------------

@Composable
fun FilesScreen(store: TokenStore, api: FeatherApiClient, state: ServerState) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var path by remember { mutableStateOf("/") }
    var listing by remember { mutableStateOf<dev.featheros.client.network.FileListing?>(null) }
    var view by remember { mutableStateOf(0) }
    var query by remember { mutableStateOf("") }
    var message by remember { mutableStateOf<String?>(null) }
    val token = store.loadToken()

    // System back (including the predictive-back gesture) goes up a folder before leaving Files.
    BackHandler(enabled = path != "/") { path = listing?.parent ?: "/" }

    LaunchedEffect(path, state.endpoint.url) {
        if (token == null || !state.online) return@LaunchedEffect
        api.listFiles(state.endpoint.url, token, path).onSuccess { listing = it }.onFailure { message = it.message }
    }
    val upload = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty() || token == null) return@rememberLauncherForActivityResult
        scope.launch {
            var n = 0
            for (u in uris) {
                val (name, bytes) = readUri(context, u) ?: continue
                api.peerSend(state.endpoint.url, token, "server", name, bytes).onSuccess { n++ }.onFailure { message = it.message }
            }
            if (n > 0) message = "Uploaded $n file${if (n == 1) "" else "s"} to /Inbox"
        }
    }

    Box(Modifier.fillMaxSize()) {
        ScreenColumn {
            Row(verticalAlignment = Alignment.CenterVertically) {
                T("/DATA${if (path == "/") "" else path}", size = 13.5.sp, color = C.Muted, mono = true, modifier = Modifier.weight(1f), maxLines = 1)
                if (path != "/") PillButton("Up", small = true, icon = "chevronUp") { path = listing?.parent ?: "/" }
            }
            PageTitle(if (path == "/") "Files" else path.trimEnd('/').substringAfterLast('/'))
            OfflineNote(state)
            Field("", query, { query = it }, placeholder = "Search this folder")
            Segmented(listOf("Folders", "Recent"), view, { view = it })
            val l = listing
            if (l != null) {
                val vols = state.snap?.disks?.filterNot { it.mountPoint.startsWith("/boot") }.orEmpty()
                val total = if (l.total > 0) l.total else vols.sumOf { it.total }
                val available = if (l.total > 0) l.available else vols.sumOf { it.available }
                InkCard(Modifier.fillMaxWidth()) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        val used = if (total > 0) (total - available).toFloat() / total else 0f
                        Ring(used, 56.dp, stroke = 7.dp) { T("${(used * 100).toInt()}%", size = 12.sp, color = Color.White, weight = FontWeight.SemiBold) }
                        Column {
                            T("Free space", size = 13.sp, color = C.OnInkMuted)
                            StatNumber(formatBytes(available).substringBefore(' '), formatBytes(available).substringAfter(' ') + " free", size = 26.sp)
                        }
                    }
                }
                val q = query.trim().lowercase()
                val rows = l.entries
                    .filter { q.isEmpty() || it.name.lowercase().contains(q) }
                    .let { if (view == 1) it.sortedByDescending(FileEntry::modified) else it.sortedWith(compareBy<FileEntry> { it.kind != "dir" }.thenBy { it.name.lowercase() }) }
                // Opening a folder slides its contents in from the right; going up slides back.
                AnimatedContent(
                    targetState = l.path to rows,
                    contentKey = { it.first },
                    transitionSpec = {
                        val deeper = targetState.first.count { it == '/' } >= initialState.first.count { it == '/' } && targetState.first != "/"
                        val dir = if (deeper) 1 else -1
                        (slideInHorizontally(tween(FeatherMotion.SLOW, easing = FeatherMotion.EaseOut)) { dir * it / 6 } + fadeIn(tween(FeatherMotion.BASE))) togetherWith
                            (slideOutHorizontally(tween(FeatherMotion.BASE, easing = FeatherMotion.EaseOut)) { -dir * it / 8 } + fadeOut(tween(FeatherMotion.FAST)))
                    },
                    label = "folder",
                ) { (_, rows) ->
                Card(Modifier.fillMaxWidth(), padding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 6.dp)) {
                    Column {
                        if (rows.isEmpty()) T("Nothing here.", size = 14.sp, color = C.Muted, modifier = Modifier.padding(vertical = 14.dp))
                        rows.forEachIndexed { i, e ->
                            if (i > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(C.Line))
                            val isDir = e.kind == "dir"
                            ListRow(
                                icon = if (isDir) "folder" else iconForFile(e.name),
                                tint = if (isDir) tintFor(e.name) else Tint.NEUTRAL,
                                title = e.name,
                                subtitle = (if (isDir) "" else "${formatBytes(e.size, 1)} · ") + dateLabel(e.modified),
                                trailing = { LineIcon(if (isDir) "ext" else "download", size = 16.dp, color = C.Muted) },
                                onClick = {
                                    if (isDir) path = e.path
                                    else if (token != null) scope.launch {
                                        message = "Opening ${e.name}…"
                                        message = openRemoteFile(context, api, api.fileUrl(state.endpoint.url, e.path), token, e.name, e.mime)
                                    }
                                },
                            )
                        }
                    }
                }
                }
            }
            if (message != null) T(message!!, size = 13.sp, color = C.Muted)
        }
        Box(
            Modifier.align(Alignment.BottomEnd).padding(end = 22.dp, bottom = 150.dp).size(58.dp).clip(CircleShape).background(C.Ink)
                .pressable({ upload.launch(arrayOf("*/*")) }, state.online),
            contentAlignment = Alignment.Center,
        ) { LineIcon("plus", size = 24.dp, color = Color.White, stroke = 2f) }
    }
}

private fun iconForFile(name: String): String = when (name.substringAfterLast('.', "").lowercase()) {
    "jpg", "jpeg", "png", "heic", "gif", "webp" -> "image"
    "mp4", "mkv", "mov", "avi", "webm" -> "film"
    "zip", "tar", "gz", "7z", "rar" -> "archive"
    else -> "doc"
}

private fun dateLabel(epoch: Long): String =
    if (epoch <= 0) "" else SimpleDateFormat("MMM d · HH:mm", Locale.getDefault()).format(Date(epoch * 1000))

/** Downloads a file into the app cache and opens it with the right app. */
private suspend fun openRemoteFile(context: android.content.Context, api: FeatherApiClient, url: String, token: String, name: String, mime: String?): String? {
    val bytes = api.downloadBytes(url, token).getOrElse { return it.message }
    val file = withContext(Dispatchers.IO) {
        File(context.cacheDir, "open").apply { mkdirs() }.resolve(name.replace('/', '_')).apply { writeBytes(bytes) }
    }
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
    val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime ?: "*/*").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    return runCatching { context.startActivity(intent); null }.getOrElse { "No app on this phone can open $name" }
}

fun readUri(context: android.content.Context, uri: Uri): Pair<String, ByteArray>? = runCatching {
    val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) c.getString(0) else null
    } ?: "file"
    val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
    name to bytes
}.getOrNull()

// ---------------------------------------------------------------------------
// M4 Photo backup
// ---------------------------------------------------------------------------

@Composable
fun PhotosScreen(store: TokenStore, state: ServerState, header: (@Composable () -> Unit)? = null) {
    val context = LocalContext.current
    var profile by remember { mutableStateOf(store.getProfile()) }
    val work by remember { WorkManager.getInstance(context).getWorkInfosByTagFlow(MediaBackupWorker.TAG_BACKUP) }.collectAsState(initial = emptyList())
    val active = work.firstOrNull { it.state == WorkInfo.State.RUNNING }
    val nowWork by remember { WorkManager.getInstance(context).getWorkInfosForUniqueWorkFlow(MediaBackupWorker.ONE_TIME_WORK_NAME) }.collectAsState(initial = emptyList())
    val queued = nowWork.any { it.state == WorkInfo.State.ENQUEUED }
    val running = active != null
    var limited by remember { mutableStateOf(MediaBackupWorker.isLimitedAccess(context)) }
    // Show the result of a run as soon as it finishes.
    LaunchedEffect(running) { if (!running) profile = store.getProfile() }
    val thumbs = remember { mutableStateOf<List<ImageBitmap>>(emptyList()) }
    val doneNow = active?.progress?.getInt(MediaBackupWorker.PROGRESS_DONE, -1)?.takeIf { it >= 0 }
    val totalNow = active?.progress?.getInt(MediaBackupWorker.PROGRESS_TOTAL, -1)?.takeIf { it > 0 }
    val done = doneNow ?: store.getText(MediaBackupWorker.KEY_DONE)?.toIntOrNull()
    val total = totalNow ?: store.getText(MediaBackupWorker.KEY_TOTAL)?.toIntOrNull()

    val permissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        limited = MediaBackupWorker.isLimitedAccess(context)
        if (MediaBackupWorker.canReadMedia(context)) MediaBackupWorker.triggerImmediate(context)
    }

    LaunchedEffect(Unit) {
        thumbs.value = withContext(Dispatchers.IO) { recentThumbnails(context, 9) }
    }

    ScreenColumn {
        if (header != null) header() else PageTitle("Photo backup")
        T("Backs up to /DATA/Backups/${profile.deviceId}/Camera and shows in Feather Gallery", size = 13.sp, color = C.Muted, mono = true)
        InkCard(Modifier.fillMaxWidth(), radius = 28.dp) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                val fraction = if (done != null && total != null && total > 0) done.toFloat() / total else if (profile.lastCameraSyncEpoch > 0) 1f else 0f
                Ring(fraction.coerceIn(0f, 1f), 84.dp, stroke = 8.dp) {
                    LineIcon(if (running) "refresh" else if (fraction >= 1f) "check" else "upload", size = 26.dp, color = Color.White)
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    T(
                        when {
                            running -> "Backing up…"
                            total != null && done != null && done >= total -> "Up to date"
                            profile.lastCameraSyncEpoch > 0 -> "Partly backed up"
                            else -> "Not backed up yet"
                        },
                        size = 20.sp,
                        weight = FontWeight.SemiBold,
                        color = Color.White,
                    )
                    if (done != null && total != null) {
                        T("${"%,d".format(done)} of ${"%,d".format(total)} on this phone backed up", size = 13.sp, color = Color.White)
                    }
                    if (running) {
                        T(
                            when (state.endpoint.routeKind) {
                                RouteKind.LAN -> "Straight to the server over Wi-Fi"
                                RouteKind.VPN -> "Through the remote address (slower)"
                                RouteKind.OFFLINE -> "Waiting for the server"
                            },
                            size = 13.sp,
                            color = C.OnInkMuted,
                        )
                    }
                    val held = store.getText(MediaBackupWorker.KEY_HELD)?.toIntOrNull() ?: 0
                    if (held > 0 && !running) {
                        T("$held video${if (held == 1) "" else "s"} wait for Wi-Fi", size = 13.sp, color = Color.White)
                    }
                    T(
                        if (profile.lastCameraSyncEpoch > 0) "${profile.lastCameraCount} new last time · ${ago(profile.lastCameraSyncEpoch)}" else "Every photo on the phone is backed up, newest first.",
                        size = 13.sp,
                        color = C.OnInkMuted,
                    )
                }
            }
        }
        if (limited) {
            Card(Modifier.fillMaxWidth(), color = C.Subtle) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    T("Feather can only see some of your photos", size = 15.sp, weight = FontWeight.SemiBold)
                    T("Android is set to share only the photos you picked. To back up everything, choose \"Allow all\" under Photos and videos.", size = 13.sp, color = C.Muted)
                    PillButton("Allow all photos", small = true) {
                        context.startActivity(
                            Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        )
                    }
                }
            }
        }
        PillButton(if (running || queued) "Backing up…" else "Back up now", Modifier.fillMaxWidth(), icon = "upload", primary = true, enabled = !running && !queued && state.online) {
            permissions.launch(backupPermissions())
        }
        BackupSettings(store) { if (it) permissions.launch(backupPermissions()) }
        T(
            "Check everything again",
            size = 13.5.sp,
            weight = FontWeight.SemiBold,
            color = C.Muted,
            modifier = Modifier.clickable(enabled = !running && state.online) {
                MediaBackupWorker.forgetIndex(context)
                permissions.launch(backupPermissions())
            }.padding(vertical = 4.dp),
        )
        if (thumbs.value.isNotEmpty()) {
            T("Newest on this phone", size = 17.sp, weight = FontWeight.SemiBold)
            thumbs.value.chunked(3).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    row.forEach { bmp ->
                        Image(bmp, null, contentScale = ContentScale.Crop, modifier = Modifier.weight(1f).aspectRatio(1f).clip(RoundedCornerShape(16.dp)))
                    }
                    repeat(3 - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

/** Photos, videos and (Android 10+) their location, for the backup. */
fun backupPermissions(): Array<String> = buildList {
    if (Build.VERSION.SDK_INT >= 33) {
        add(Manifest.permission.READ_MEDIA_IMAGES)
        add(Manifest.permission.READ_MEDIA_VIDEO)
    } else {
        add(Manifest.permission.READ_EXTERNAL_STORAGE)
    }
    if (Build.VERSION.SDK_INT >= 34) add(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)
    if (Build.VERSION.SDK_INT >= 29) add(Manifest.permission.ACCESS_MEDIA_LOCATION)
    if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
}.toTypedArray()

/**
 * The photo backup switches. Shown on the Photo backup screen and in the
 * app's settings. [onEnabled] runs when a switch that needs photo access is
 * turned on, so the caller can ask for it.
 */
@Composable
fun BackupSettings(store: TokenStore, onEnabled: (Boolean) -> Unit) {
    val context = LocalContext.current
    var hourly by remember { mutableStateOf(store.getProfile().autoCameraBackup) }
    var onNew by remember { mutableStateOf(store.getFlag(MediaBackupWorker.FLAG_ON_NEW_MEDIA, false)) }
    var wifiOnly by remember { mutableStateOf(store.getFlag(MediaBackupWorker.FLAG_WIFI_ONLY, true)) }
    var videos by remember { mutableStateOf(store.getFlag(MediaBackupWorker.FLAG_VIDEOS, false)) }
    var videosWifiOnly by remember { mutableStateOf(store.getFlag(MediaBackupWorker.FLAG_VIDEOS_WIFI_ONLY, true)) }
    fun reschedule() {
        if (hourly) MediaBackupWorker.schedulePeriodic(context, true)
        if (onNew) MediaBackupWorker.scheduleOnNewMedia(context, true)
    }
    Card(Modifier.fillMaxWidth(), padding = androidx.compose.foundation.layout.PaddingValues(horizontal = 18.dp, vertical = 6.dp)) {
        Column {
            SettingRow("Back up new photos automatically", "As soon as a new photo or video is in your gallery", onNew) {
                onNew = it
                store.setFlag(MediaBackupWorker.FLAG_ON_NEW_MEDIA, it)
                MediaBackupWorker.scheduleOnNewMedia(context, it)
                onEnabled(it)
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(C.Line))
            SettingRow("Check every hour", "Catches anything the instant backup missed", hourly) {
                hourly = it
                store.setAutoCameraBackup(it)
                MediaBackupWorker.schedulePeriodic(context, it)
                onEnabled(it)
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(C.Line))
            SettingRow("Back up over mobile data", "Automatic backups also run away from Wi-Fi. Uses your data plan", !wifiOnly) {
                wifiOnly = !it
                store.setFlag(MediaBackupWorker.FLAG_WIFI_ONLY, !it)
                reschedule()
            }
            if (!wifiOnly && videos) {
                Box(Modifier.fillMaxWidth().height(1.dp).background(C.Line))
                SettingRow("Videos wait for Wi-Fi", "On mobile data only photos go up; videos follow on Wi-Fi", videosWifiOnly) {
                    videosWifiOnly = it
                    store.setFlag(MediaBackupWorker.FLAG_VIDEOS_WIFI_ONLY, it)
                }
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(C.Line))
            SettingRow("Include videos", "Any size. Big videos upload in pieces and pick up where they stopped", videos) {
                videos = it
                store.setFlag(MediaBackupWorker.FLAG_VIDEOS, it)
                reschedule()
            }
        }
    }
}

@Composable
private fun SettingRow(title: String, subtitle: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            T(title, size = 15.sp, weight = FontWeight.SemiBold)
            T(subtitle, size = 12.5.sp, color = C.Muted)
        }
        Toggle(checked, onChange = onChange)
    }
}

private fun recentThumbnails(context: android.content.Context, n: Int): List<ImageBitmap> {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return emptyList()
    val out = mutableListOf<ImageBitmap>()
    runCatching {
        val uri = android.provider.MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        context.contentResolver.query(uri, arrayOf(android.provider.MediaStore.Images.Media._ID), null, null, "${android.provider.MediaStore.Images.Media.DATE_ADDED} DESC")?.use { c ->
            while (c.moveToNext() && out.size < n) {
                val id = c.getLong(0)
                val item = android.content.ContentUris.withAppendedId(uri, id)
                runCatching { context.contentResolver.loadThumbnail(item, android.util.Size(300, 300), null).asImageBitmap() }.onSuccess { out += it }
            }
        }
    }
    return out
}

// ---------------------------------------------------------------------------
// M5 PeerDrop
// ---------------------------------------------------------------------------

@Composable
fun PeerDropScreen(store: TokenStore, api: FeatherApiClient, state: ServerState) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var target by remember { mutableStateOf("server") }
    var recent by remember { mutableStateOf<List<PeerTransfer>>(emptyList()) }
    var status by remember { mutableStateOf<String?>(null) }
    val token = store.loadToken()
    val profile = store.getProfile()

    suspend fun reload() {
        if (token != null && state.online) api.peerRecent(state.endpoint.url, token).onSuccess { recent = it }
    }
    LaunchedEffect(state.online) { reload() }

    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty() || token == null) return@rememberLauncherForActivityResult
        scope.launch {
            var n = 0
            for (u in uris) {
                val (name, bytes) = readUri(context, u) ?: continue
                status = "Sending $name…"
                api.peerSend(state.endpoint.url, token, target, name, bytes).onSuccess { n++ }.onFailure { status = it.message }
            }
            if (n > 0) status = "Sent $n file${if (n == 1) "" else "s"}"
            reload()
        }
    }

    ScreenColumn {
        Row(verticalAlignment = Alignment.CenterVertically) {
            PageTitle("PeerDrop", Modifier.weight(1f))
            StatusPill(if (state.online) "Via ${routeLabel(state.endpoint.routeKind)}" else "Offline", if (state.online) "good" else "bad")
        }
        T("Send files between your phone, PC and server — at home or away.", size = 14.sp, color = C.Muted)
        val targets = state.peers.map { Triple(it.id.toString(), it.deviceName, it) }
        BoxWithConstraints(Modifier.fillMaxWidth().aspectRatio(1f)) {
            val w = maxWidth
            listOf(1f, 0.7f, 0.4f).forEach { f ->
                Box(Modifier.align(Alignment.Center).size(w * f).clip(CircleShape).border(1.dp, C.Line, CircleShape))
            }
            Box(Modifier.align(Alignment.Center)) { Avatar(store.getText("username") ?: profile.deviceName) }
            // Server at the top; devices around the outer ring.
            RadarNode("server", "Server", "server", target == "server", state.online, Modifier.align(Alignment.TopCenter)) { target = "server" }
            targets.forEachIndexed { i, (id, name, dev) ->
                val align = when (i % 4) {
                    0 -> Alignment.CenterStart
                    1 -> Alignment.CenterEnd
                    2 -> Alignment.BottomStart
                    else -> Alignment.BottomEnd
                }
                RadarNode(id, name, if (dev.platform == "android") "remote" else "vm", target == id, dev.online, Modifier.align(align)) { target = id }
            }
        }
        PillButton("Choose files to send", Modifier.fillMaxWidth(), icon = "upload", primary = true, enabled = state.online) { pick.launch(arrayOf("*/*")) }
        if (status != null) T(status!!, size = 13.sp, color = C.Muted)
        if (state.peers.isEmpty()) T("Pair Feather for Windows to send files to your PC. Files for this phone land in Downloads/Feather PeerDrop.", size = 12.5.sp, color = C.Muted)
        if (recent.isNotEmpty() || state.received.isNotEmpty()) {
            T("Recent", size = 17.sp, weight = FontWeight.SemiBold)
            Card(Modifier.fillMaxWidth(), padding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 4.dp)) {
                Column {
                    state.received.take(5).forEach { r ->
                        ListRow("download", Tint.SAGE, r.name, "from ${r.from} · ${r.location}", trailing = { StatusPill("Saved") })
                    }
                    recent.take(8).forEach { t ->
                        ListRow("upload", Tint.SAND, t.fileName, "${t.fromName} → ${t.toName} · ${formatBytes(t.size, 1)}", trailing = {
                            if (t.deliveredAt != null) StatusPill("Delivered") else StatusPill("Waiting", "warn")
                        })
                    }
                }
            }
        }
    }
}

@Composable
private fun RadarNode(id: String, name: String, icon: String, selected: Boolean, online: Boolean, modifier: Modifier, onClick: () -> Unit) {
    Column(modifier.width(96.dp).clickable(onClick = onClick), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Box(
            Modifier.size(54.dp).clip(RoundedCornerShape(17.dp)).background(if (selected) C.Fill else C.Surface)
                .border(if (selected) 0.dp else 1.dp, C.Line, RoundedCornerShape(17.dp)),
            contentAlignment = Alignment.Center,
        ) { LineIcon(icon, size = 22.dp, color = if (selected) C.OnFill else C.Text) }
        T(name, size = 12.5.sp, weight = FontWeight.SemiBold, maxLines = 1)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(if (online) C.Good else C.Track))
            T(if (online) "Online" else "Away", size = 11.sp, color = C.Muted)
        }
    }
}

// ---------------------------------------------------------------------------
// M6 Server
// ---------------------------------------------------------------------------

@Composable
fun ServerScreen(store: TokenStore, api: FeatherApiClient, state: ServerState, onSignOut: () -> Unit) {
    val scope = rememberCoroutineScope()
    val s = state.snap
    val token = store.loadToken()
    var confirm by remember { mutableStateOf<String?>(null) }
    var showAll by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var remote by remember { mutableStateOf(store.getProfile().vpnUrl ?: "") }
    var home by remember(state.endpoint.url) { mutableStateOf(store.getProfile().lanUrl ?: "") }

    ScreenColumn {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                T(s?.let { "${it.host.cpuModel.substringBefore('@').replace("Intel(R) Core(TM) ", "").trim()} · ${it.host.logicalCores} threads · ${formatBytes(it.memory.total)}" } ?: "Server", size = 13.5.sp, color = C.Muted, maxLines = 1)
                PageTitle(s?.host?.hostname ?: store.getProfile().serverName)
            }
            Box(Modifier.size(46.dp).clip(CircleShape).background(C.Surface).border(1.dp, C.Line, CircleShape).clickable { confirm = "menu" }, contentAlignment = Alignment.Center) {
                LineIcon("power", size = 20.dp, color = C.Bad)
            }
        }
        OfflineNote(state)
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            InkCard(Modifier.weight(1f).height(150.dp)) {
                Column(verticalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxHeight()) {
                    T("CPU", size = 14.sp, color = C.OnInkMuted)
                    StatNumber(s?.cpu?.usage?.toInt()?.toString() ?: "—", "%")
                    Row(Modifier.height(30.dp), horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.Bottom) {
                        (s?.cpu?.perCore ?: emptyList()).take(8).forEach { v ->
                            Box(Modifier.width(9.dp).fillMaxHeight((v / 100f).coerceIn(0.1f, 1f)).clip(RoundedCornerShape(3.dp)).background(Color.White))
                        }
                    }
                }
            }
            InkCard(Modifier.weight(1f).height(150.dp)) {
                Column(verticalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxHeight()) {
                    T("Memory", size = 14.sp, color = C.OnInkMuted)
                    val m = s?.memory
                    StatNumber(m?.let { formatBytes(it.used, 1).substringBefore(' ') } ?: "—", m?.let { formatBytes(it.used, 1).substringAfter(' ') } ?: "")
                    Bar(if (m != null && m.total > 0) m.used.toFloat() / m.total else 0f)
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            InkCard(Modifier.weight(1f)) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    T("Temperature", size = 14.sp, color = C.OnInkMuted)
                    StatNumber(s?.cpu?.temperature?.toInt()?.toString() ?: "—", "°C")
                }
            }
            InkCard(Modifier.weight(1f)) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    T("Load", size = 14.sp, color = C.OnInkMuted)
                    StatNumber(s?.load?.firstOrNull()?.let { "%.2f".format(it) } ?: "—")
                }
            }
        }
        Card(Modifier.fillMaxWidth(), padding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 8.dp)) {
            Column {
                Row(Modifier.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    T("Containers", size = 17.sp, weight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    T("${state.containers.count { it.state == "running" }} of ${state.containers.size} running", size = 13.sp, color = C.Muted)
                }
                val list = if (showAll) state.containers else state.containers.take(4)
                list.forEach { c ->
                    val name = c.name.trimStart('/')
                    ListRow("box", tintFor(name), name, c.image.substringAfterLast('/').take(40), trailing = {
                        Toggle(c.state == "running", enabled = busy == null && token != null) { on ->
                            busy = c.id
                            scope.launch {
                                api.containerAction(state.endpoint.url, token!!, c.id, if (on) "start" else "stop")
                                    .onFailure { message = it.message }
                                api.fetchContainers(state.endpoint.url, token).onSuccess { state.containers = it }
                                busy = null
                            }
                        }
                    })
                }
                if (state.containers.size > 4) {
                    T(if (showAll) "Show fewer" else "Show all ${state.containers.size}", size = 14.sp, weight = FontWeight.SemiBold, modifier = Modifier.clickable { showAll = !showAll }.padding(vertical = 12.dp))
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            PillButton("Restart", Modifier.weight(1f), icon = "refresh", enabled = state.online) { confirm = "reboot" }
            PillButton("Shut down", Modifier.weight(1f), icon = "power", danger = true, enabled = state.online) { confirm = "shutdown" }
        }
        if (message != null) T(message!!, size = 13.sp, color = C.Muted)

        T("Appearance", size = 17.sp, weight = FontWeight.SemiBold, modifier = Modifier.padding(top = 8.dp))
        Card(Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Label("Theme")
                val options = listOf("system" to "Same as phone", "light" to "Light", "dark" to "Dark")
                Segmented(
                    options.map { it.second },
                    options.indexOfFirst { it.first == dev.featheros.client.ui.theme.AppTheme.choice }.coerceAtLeast(0),
                    { dev.featheros.client.ui.theme.AppTheme.set(store, options[it].first) },
                    Modifier.fillMaxWidth(),
                )
            }
        }

        T("Photo backup", size = 17.sp, weight = FontWeight.SemiBold, modifier = Modifier.padding(top = 8.dp))
        val backupPerms = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {}
        BackupSettings(store) { if (it) backupPerms.launch(backupPermissions()) }

        T("Connection", size = 17.sp, weight = FontWeight.SemiBold, modifier = Modifier.padding(top = 8.dp))
        Card(Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Field("Home network (found automatically on your Wi-Fi)", home, { home = it }, placeholder = "http://192.168.1.10:8080", mono = true)
                Field("Remote address (HTTPS — works with AdGuard, no VPN)", remote, { remote = it }, placeholder = "https://feather.example.ts.net:8443", mono = true)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    PillButton("Save", small = true) {
                        store.updateVpnUrl(dev.featheros.client.network.ServerDiscovery.normalizeUrl(remote))
                        store.updateLanUrl(dev.featheros.client.network.ServerDiscovery.normalizeUrl(home))
                        state.endpoint = state.endpoint.copy(routeKind = RouteKind.OFFLINE)
                        message = "Addresses saved"
                    }
                    PillButton("Sign out of this phone", small = true, danger = true) { onSignOut() }
                }
            }
        }
    }

    if (confirm != null) {
        val action = confirm
        AlertDialog(
            onDismissRequest = { confirm = null },
            title = { Text(if (action == "shutdown") "Shut down the server?" else if (action == "reboot") "Restart the server?" else "Power") },
            text = {
                Text(
                    when (action) {
                        "shutdown" -> "Apps and shares stop until someone turns the server on again."
                        "reboot" -> "Apps and shares are unavailable for a minute or two."
                        else -> "Restart or shut down ${s?.host?.hostname ?: "the server"}."
                    },
                )
            },
            confirmButton = {
                if (action == "menu") {
                    TextButton({ confirm = "reboot" }) { Text("Restart") }
                } else {
                    TextButton({
                        confirm = null
                        if (token != null) scope.launch {
                            api.power(state.endpoint.url, token, action!!)
                                .onSuccess { message = if (action == "shutdown") "Shutting down…" else "Restarting…" }
                                .onFailure { message = it.message }
                        }
                    }) { Text(if (action == "shutdown") "Shut down" else "Restart", color = if (action == "shutdown") C.Bad else C.Text) }
                }
            },
            dismissButton = {
                if (action == "menu") TextButton({ confirm = "shutdown" }) { Text("Shut down", color = C.Bad) }
                else TextButton({ confirm = null }) { Text("Cancel") }
            },
        )
    }
}
