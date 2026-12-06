package dev.featheros.client.ui.v3

import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.material3.Text
import dev.featheros.client.network.DeviceTokenRequest
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C
import kotlinx.coroutines.launch

/** Plain v3 input: 16sp text so nothing zooms, grey fill, ink focus ring. */
@Composable
fun Field(
    label: String,
    value: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    password: Boolean = false,
    mono: Boolean = false,
    keyboard: KeyboardType = KeyboardType.Text,
) {
    var focused by remember { mutableStateOf(false) }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (label.isNotBlank()) T(label, size = 13.sp, weight = FontWeight.Medium, color = C.Body)
        BasicTextField(
            value = value,
            onValueChange = onChange,
            singleLine = true,
            visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(keyboardType = if (password) KeyboardType.Password else keyboard),
            textStyle = TextStyle(fontSize = 16.sp, color = C.Text, fontFamily = if (mono) FontFamily.Monospace else FontFamily.SansSerif),
            cursorBrush = SolidColor(C.Text),
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(if (focused) C.Surface else C.Subtle)
                .border(1.dp, if (focused) C.Text else C.Line, RoundedCornerShape(14.dp))
                .onFocusChanged { focused = it.isFocused },
            decorationBox = { inner ->
                Box(Modifier.padding(horizontal = 16.dp), contentAlignment = Alignment.CenterStart) {
                    if (value.isEmpty() && placeholder.isNotEmpty()) T(placeholder, size = 16.sp, color = C.Muted, mono = mono)
                    inner()
                }
            },
        )
    }
}

/** M1 — sign in: black top half, white bottom sheet with the server found on Wi-Fi. */
/** TokenStore flag: keep this phone signed in (on by default). */
const val REMEMBER = "remember_me"

@Composable
fun SignInScreen(store: TokenStore, api: FeatherApiClient, onPaired: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val discovered by remember { ServerDiscovery.discoverLan(context) }.collectAsState(initial = emptyList())
    var selected by remember { mutableStateOf<String?>(null) }
    var manual by remember { mutableStateOf("") }
    var remote by remember { mutableStateOf("") }
    var showRemote by remember { mutableStateOf(false) }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var totp by remember { mutableStateOf("") }
    var needTotp by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(store.getText("signin_notice").also { if (it != null) store.setText("signin_notice", null) }) }
    var rememberMe by remember { mutableStateOf(store.getFlag(REMEMBER, true)) }

    // Remember me: fill in the last server, remote address and username.
    LaunchedEffect(Unit) {
        if (!rememberMe) return@LaunchedEffect
        val p = store.getProfile()
        p.lanUrl?.let { manual = it }
        p.vpnUrl?.let {
            remote = it
            showRemote = true
        }
        store.getText("username")?.let { username = it }
    }

    val chosen = selected ?: discovered.firstOrNull()?.url
    val target = if (chosen != null && manual.isBlank()) chosen else ServerDiscovery.normalizeUrl(manual.ifBlank { remote })

    val view = androidx.compose.ui.platform.LocalView.current
    androidx.compose.runtime.DisposableEffect(Unit) {
        val window = (view.context as? android.app.Activity)?.window
        val ctl = window?.let { androidx.core.view.WindowCompat.getInsetsController(it, view) }
        val previous = ctl?.isAppearanceLightStatusBars
        ctl?.isAppearanceLightStatusBars = false
        onDispose { if (previous != null) ctl.isAppearanceLightStatusBars = previous }
    }
    Column(Modifier.fillMaxSize().background(C.Ink)) {
        Column(Modifier.statusBarsPadding().padding(start = 24.dp, end = 24.dp, top = 40.dp, bottom = 28.dp)) {
            Box(Modifier.size(56.dp).clip(RoundedCornerShape(18.dp)).background(Color.White), contentAlignment = Alignment.Center) {
                LineIcon("feather", size = 28.dp, color = C.Ink, stroke = 2f)
            }
            Spacer(Modifier.height(26.dp))
            Text(
                buildAnnotatedString {
                    append("Your home server, in your ")
                    withStyle(SpanStyle(color = C.AccentOnInk)) { append("pocket.") }
                },
                style = TextStyle(fontSize = 32.sp, lineHeight = 36.sp, fontWeight = FontWeight.SemiBold, color = Color.White, letterSpacing = (-1).sp),
            )
        }
        Column(
            Modifier
                .fillMaxWidth()
                .weight(1f)
                .clip(RoundedCornerShape(topStart = 32.dp, topEnd = 32.dp))
                .background(C.Surface)
                .verticalScroll(rememberScrollState())
                .imePadding()
                .navigationBarsPadding()
                .padding(horizontal = 22.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                Box(Modifier.size(width = 40.dp, height = 5.dp).clip(CircleShape).background(C.Track))
            }
            Label(if (discovered.isEmpty()) "Looking on your Wi-Fi…" else "Found on your Wi-Fi")
            discovered.forEach { s ->
                val on = chosen == s.url && manual.isBlank()
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(18.dp))
                        .background(C.Subtle)
                        .border(if (on) 1.5.dp else 0.dp, if (on) C.Text else Color.Transparent, RoundedCornerShape(18.dp))
                        .clickable { selected = s.url; manual = "" }
                        .padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    IconTile("server", Tint.INK, size = 42.dp, radius = 13.dp, iconSize = 19.dp)
                    Column(Modifier.weight(1f)) {
                        T(s.name.removePrefix("Feather OS on "), size = 15.sp, weight = FontWeight.SemiBold)
                        T("${s.host} · LAN", size = 12.5.sp, color = C.Muted, mono = true)
                    }
                    StatusPill("Online")
                }
            }
            Field("Server address", manual, { manual = it }, placeholder = if (discovered.isEmpty()) "http://192.168.1.10:8080" else "Or type another address", mono = true, keyboard = KeyboardType.Uri)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Field("Username", username, { username = it }, Modifier.weight(1f))
                Field("Password", password, { password = it }, Modifier.weight(1f), password = true)
            }
            if (needTotp) Field("Two-factor code", totp, { totp = it.filter(Char::isDigit) }, mono = true, keyboard = KeyboardType.NumberPassword)
            Row(Modifier.fillMaxWidth().clickable { rememberMe = !rememberMe }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Column(Modifier.weight(1f)) {
                    T("Remember me", size = 15.sp, weight = FontWeight.SemiBold)
                    T(if (rememberMe) "Stay signed in and remember the server and username." else "Sign out each time the app is closed.", size = 12.5.sp, color = C.Muted)
                }
                Toggle(rememberMe) { rememberMe = it }
            }
            if (error != null) {
                T(error!!, size = 13.sp, color = C.Bad, modifier = Modifier.clip(RoundedCornerShape(14.dp)).background(C.BadSoft).padding(12.dp).fillMaxWidth())
            }
            PillButton(
                if (busy) "Signing in…" else "Sign in",
                modifier = Modifier.fillMaxWidth().height(54.dp),
                primary = true,
                enabled = !busy && target != null && username.isNotBlank() && password.isNotBlank(),
            ) {
                val first = target ?: return@PillButton
                busy = true
                error = null
                scope.launch {
                    // Away from home (mobile data) the home address can't be reached:
                    // then sign in through the remote address instead.
                    val remoteUrl = ServerDiscovery.normalizeUrl(remote)
                    val homeUrl = if (chosen != null && manual.isBlank()) chosen else ServerDiscovery.normalizeUrl(manual)
                    val tries = listOfNotNull(first, remoteUrl).distinct()
                    val request = DeviceTokenRequest(
                        username = username.trim(),
                        password = password,
                        totpCode = totp.ifBlank { null },
                        deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim().ifBlank { "Android" },
                    )
                    var url = tries.first()
                    var res = api.pairDevice(url, request)
                    for (next in tries.drop(1)) {
                        val failure = res.exceptionOrNull() ?: break
                        if (failure !is java.io.IOException) break
                        url = next
                        res = api.pairDevice(url, request)
                    }
                    res.onSuccess { issued ->
                        store.savePairing(
                            serverName = discovered.firstOrNull { it.url == url }?.name?.removePrefix("Feather OS on ") ?: "Feather OS",
                            lanUrl = homeUrl?.takeIf { it != remoteUrl },
                            vpnUrl = ServerDiscovery.normalizeUrl(remote),
                            deviceName = issued.deviceName,
                            token = issued.token,
                            tokenPrefix = issued.tokenPrefix,
                        )
                        store.setFlag(REMEMBER, rememberMe)
                        store.setText("username", username.trim())
                        password = ""
                        onPaired()
                    }.onFailure { err ->
                        val msg = err.message.orEmpty()
                        if (msg.contains("totp", true) || msg.contains("two-factor", true)) {
                            needTotp = true
                            error = "Enter the 6-digit code from your authenticator app."
                        } else if (err is java.io.IOException) {
                            error = if (tries.size > 1) "Can't reach your server at the home address or the remote address. Check the remote address works from outside your home." else if (remoteUrl == null) "Can't reach your server. Away from home? Add your remote address under Connect from anywhere." else "Can't reach your server at $url."
                        } else {
                            error = msg.ifBlank { "Could not sign in." }
                        }
                    }
                    busy = false
                }
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(C.Subtle)
                    .clickable { showRemote = !showRemote }
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    LineIcon("globe", size = 18.dp, color = C.Body)
                    T("Connect from anywhere", size = 14.sp, weight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    LineIcon("plus", size = 16.dp, color = C.Muted)
                }
                if (showRemote) {
                    T(
                        "Add your server's HTTPS address (Tailscale Funnel or Cloudflare Tunnel link). Feather switches to it automatically outside your home Wi-Fi — no VPN app on the phone, so AdGuard can stay on.",
                        size = 12.5.sp,
                        color = C.Muted,
                    )
                    Field("Remote address", remote, { remote = it }, placeholder = "https://feather.example.ts.net:8443", mono = true, keyboard = KeyboardType.Uri)
                }
            }
            Spacer(Modifier.width(1.dp))
        }
    }
}
