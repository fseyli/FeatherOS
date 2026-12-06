package dev.featheros.client.ui

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.app.NotificationCompat
import dev.featheros.client.R
import dev.featheros.client.network.ActiveEndpoint
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.PeerDevice
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.FeatherTheme
import dev.featheros.client.ui.v3.Card
import dev.featheros.client.ui.v3.IconTile
import dev.featheros.client.ui.v3.LineIcon
import dev.featheros.client.ui.v3.ListRow
import dev.featheros.client.ui.v3.PillButton
import dev.featheros.client.ui.v3.T
import dev.featheros.client.ui.v3.Tint
import dev.featheros.client.ui.v3.haptic
import kotlinx.coroutines.launch
import dev.featheros.client.ui.theme.FeatherColors as C

/**
 * "Send with Feather" in the Android share sheet (ACTION_SEND / SEND_MULTIPLE).
 * Lists the server Inbox and every PeerDrop device; the chosen one receives the
 * shared files or text through the server relay.
 */
class ShareReceiverActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val store = TokenStore(this)
        dev.featheros.client.ui.theme.AppTheme.load(store)
        val api = FeatherApiClient()
        val payload = readPayload()

        setContent {
            FeatherTheme(dark = dev.featheros.client.ui.theme.AppTheme.isDark()) {
                val scope = rememberCoroutineScope()
                val view = LocalView.current
                var endpoint by remember { mutableStateOf<ActiveEndpoint?>(null) }
                var devices by remember { mutableStateOf<List<PeerDevice>>(emptyList()) }
                var problem by remember { mutableStateOf<String?>(null) }
                var sending by remember { mutableStateOf<String?>(null) }
                var result by remember { mutableStateOf<String?>(null) }
                val token = store.loadToken()

                LaunchedEffect(Unit) {
                    if (token == null) {
                        problem = "Open Feather first and sign in to your server."
                        return@LaunchedEffect
                    }
                    if (payload.isEmpty()) {
                        problem = "There was nothing to send."
                        return@LaunchedEffect
                    }
                    val profile = store.getProfile()
                    val ep = ServerDiscovery.resolve(this@ShareReceiverActivity, api, store)
                    if (ep.routeKind == RouteKind.OFFLINE || ep.url.isBlank()) {
                        problem = "Your server can't be reached. Check Wi-Fi, or set a remote address in Feather."
                        return@LaunchedEffect
                    }
                    endpoint = ep
                    api.peerDevices(ep.url, token).onSuccess { devices = it }
                }

                fun send(to: String, label: String) {
                    val ep = endpoint ?: return
                    if (token == null || sending != null) return
                    sending = label
                    scope.launch {
                        var sent = 0
                        var error: String? = null
                        for ((idx, item) in payload.withIndex()) {
                            sending = if (payload.size > 1) "Sending ${idx + 1} of ${payload.size}…" else "Sending to $label…"
                            val bytes = item.read() ?: continue
                            api.peerSend(ep.url, token, to, item.name, bytes).onSuccess { sent++ }.onFailure { error = it.message }
                        }
                        sending = null
                        if (sent > 0) {
                            view.haptic(confirm = true)
                            val where = if (to == "server") "your server's Inbox" else label
                            result = if (sent == 1) "Sent to $where" else "Sent $sent items to $where"
                            notifyComplete(result!!)
                        } else {
                            problem = error ?: "Nothing could be sent."
                        }
                    }
                }

                val noRipple = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
                Box(
                    Modifier.fillMaxSize().background(Color(0x66000000)).clickable(noRipple, null) { if (sending == null) finish() },
                    contentAlignment = Alignment.BottomCenter,
                ) {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clickable(noRipple, null) {}
                            .clip(RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp))
                            .background(C.Bg)
                            .navigationBarsPadding()
                            .padding(20.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        Box(Modifier.align(Alignment.CenterHorizontally).size(width = 40.dp, height = 4.dp).clip(CircleShape).background(C.LineStrong))
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Box(Modifier.size(40.dp).clip(RoundedCornerShape(13.dp)).background(C.Ink), contentAlignment = Alignment.Center) {
                                LineIcon("feather", size = 20.dp, color = Color.White)
                            }
                            Column(Modifier.weight(1f)) {
                                T("Send with Feather", size = 19.sp, weight = FontWeight.SemiBold)
                                T(
                                    if (payload.size == 1) payload.first().name else "${payload.size} items",
                                    size = 13.sp,
                                    color = C.Muted,
                                    maxLines = 1,
                                )
                            }
                        }
                        when {
                            result != null -> Card(Modifier.fillMaxWidth()) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    IconTile("check", Tint.SAGE, size = 40.dp, radius = 12.dp)
                                    T(result!!, size = 15.sp, weight = FontWeight.SemiBold)
                                }
                            }
                            problem != null -> Card(Modifier.fillMaxWidth()) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    IconTile("alert", Tint.ROSE, size = 40.dp, radius = 12.dp)
                                    T(problem!!, size = 14.sp, color = C.Text2)
                                }
                            }
                            endpoint == null -> T("Connecting to your server…", size = 14.sp, color = C.Muted)
                            else -> Card(Modifier.fillMaxWidth(), padding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 4.dp)) {
                                Column {
                                    ListRow("inbox", Tint.SAGE, "Server Inbox", "Saved to /DATA/Inbox", onClick = { send("server", "Server Inbox") })
                                    devices.forEach { d ->
                                        Box(Modifier.fillMaxWidth().height(1.dp).background(C.Line))
                                        ListRow(
                                            icon = if (d.platform.contains("android", true) || d.platform.contains("ios", true)) "phone" else "pc",
                                            tint = if (d.online) Tint.SKY else Tint.NEUTRAL,
                                            title = d.deviceName,
                                            subtitle = if (d.online) "Online · receives in seconds" else "Offline · gets it when back online",
                                            onClick = { send(d.id.toString(), d.deviceName) },
                                        )
                                    }
                                }
                            }
                        }
                        if (sending != null) T(sending!!, size = 13.sp, color = C.Muted)
                        PillButton(if (result != null || problem != null) "Done" else "Cancel", Modifier.fillMaxWidth()) { finish() }
                    }
                }
            }
        }
    }

    /** One shared file or text snippet; bytes are read only when it is sent. */
    private class Item(val name: String, val read: () -> ByteArray?)

    private fun readPayload(): List<Item> {
        val uris = extractSharedUris(intent)
        if (uris.isNotEmpty()) {
            return uris.map { uri ->
                Item(resolveDisplayName(uri) ?: "shared-${System.currentTimeMillis()}.bin") {
                    runCatching { contentResolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull()
                }
            }
        }
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)
        if (text.isNullOrBlank()) return emptyList()
        return listOf(Item("shared-note-${System.currentTimeMillis() / 1000}.txt") { text.toByteArray(Charsets.UTF_8) })
    }

    private fun extractSharedUris(intent: Intent?): List<Uri> {
        if (intent == null) return emptyList()
        return when (intent.action) {
            Intent.ACTION_SEND -> {
                val uri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(Intent.EXTRA_STREAM)
                }
                listOfNotNull(uri)
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val list = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                }
                list.orEmpty()
            }
            else -> emptyList()
        }
    }

    private fun resolveDisplayName(uri: Uri): String? {
        val cursor = runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
        }.getOrNull() ?: return uri.lastPathSegment
        cursor.use { c ->
            if (c.moveToFirst()) {
                val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (idx >= 0) return c.getString(idx)
            }
        }
        return uri.lastPathSegment
    }

    private fun notifyComplete(text: String) {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            nm.createNotificationChannel(
                NotificationChannel("feather_inbox", "Feather Inbox", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        val notif = NotificationCompat.Builder(this, "feather_inbox")
            .setSmallIcon(R.drawable.ic_stat_feather)
            .setContentTitle("Feather")
            .setContentText(text)
            .setAutoCancel(true)
            .build()
        runCatching { nm.notify(4201, notif) }
    }
}
