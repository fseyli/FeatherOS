package dev.featheros.client.ui.v3

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors as C

/** Draws a v3 line icon from its SVG path data. */
@Composable
fun LineIcon(name: String, modifier: Modifier = Modifier, size: Dp = 20.dp, color: Color = C.Text, stroke: Float = LineIcons.stroke(size.value)) {
    val d = LineIcons.paths[name] ?: LineIcons.paths.getValue("info")
    val path = remember(d) { PathParser().parsePathString(d).toPath() }
    Canvas(modifier.size(size)) {
        val k = this.size.minDimension / 24f
        scale(k, k, pivot = androidx.compose.ui.geometry.Offset.Zero) {
            drawPath(path, color, style = Stroke(width = stroke, cap = StrokeCap.Round, join = StrokeJoin.Round))
        }
    }
}

/** Text with the v3 type defaults. */
@Composable
fun T(
    text: String,
    size: TextUnit = 14.sp,
    weight: FontWeight = FontWeight.Normal,
    color: Color = C.Text,
    modifier: Modifier = Modifier,
    mono: Boolean = false,
    tracking: TextUnit = TextUnit.Unspecified,
    maxLines: Int = Int.MAX_VALUE,
) {
    Text(
        text,
        modifier = modifier,
        maxLines = maxLines,
        overflow = TextOverflow.Ellipsis,
        style = TextStyle(
            fontSize = size,
            fontWeight = weight,
            color = color,
            fontFamily = if (mono) GeistMono else Geist,
            letterSpacing = tracking,
            fontFeatureSettings = "tnum",
        ),
    )
}

@Composable
fun PageTitle(text: String, modifier: Modifier = Modifier) =
    T(text, size = 34.sp, weight = FontWeight.SemiBold, tracking = (-1.1).sp, modifier = modifier, maxLines = 1)

@Composable
fun Label(text: String, color: Color = C.Muted, modifier: Modifier = Modifier) =
    T(text.uppercase(), size = 12.sp, weight = FontWeight.SemiBold, color = color, tracking = 0.6.sp, modifier = modifier)

/** Press feedback: scale 0.97 over 150 ms. */
@Composable
fun Modifier.pressable(onClick: () -> Unit, enabled: Boolean = true): Modifier {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val s by animateFloatAsState(if (pressed && enabled) 0.97f else 1f, tween(150, easing = FastOutSlowInEasing), label = "press")
    return this
        .scale(s)
        .clickable(interactionSource = source, indication = null, enabled = enabled, onClick = onClick)
}

/** White card, radius 24, ring + soft shadow. */
@Composable
fun Card(modifier: Modifier = Modifier, padding: PaddingValues = PaddingValues(18.dp), color: Color = C.Surface, content: @Composable () -> Unit) {
    Box(
        modifier
            .shadow(10.dp, RoundedCornerShape(24.dp), ambientColor = Color(0x14171716), spotColor = Color(0x14171716))
            .clip(RoundedCornerShape(24.dp))
            .background(color)
            .border(1.dp, C.Line.copy(alpha = 0.6f), RoundedCornerShape(24.dp))
            .padding(padding),
    ) { content() }
}

/** Black stat card (every number card is black). */
@Composable
fun InkCard(modifier: Modifier = Modifier, radius: Dp = 24.dp, padding: PaddingValues = PaddingValues(18.dp), content: @Composable () -> Unit) {
    Box(modifier.clip(RoundedCornerShape(radius)).background(C.Ink).padding(padding)) { content() }
}

@Composable
fun StatNumber(value: String, unit: String = "", size: TextUnit = 30.sp, color: Color = Color.White) {
    Row(verticalAlignment = Alignment.Bottom) {
        T(countUp(value), size = size, weight = FontWeight.SemiBold, color = color, tracking = (-0.9).sp)
        if (unit.isNotEmpty()) T(unit, size = 15.sp, color = C.OnInkMuted, modifier = Modifier.padding(start = 2.dp, bottom = 3.dp))
    }
}

/**
 * Counts a plain figure ("12.4", "1,024") towards its new value instead of
 * jumping. Text that is not a number is returned unchanged.
 */
@Composable
fun countUp(text: String): String {
    val target = text.replace(",", "").toDoubleOrNull()
    val anim = remember { Animatable(target?.toFloat() ?: 0f) }
    LaunchedEffect(target) {
        if (target != null) anim.animateTo(target.toFloat(), tween(FeatherMotion.SLOW + 100, easing = FeatherMotion.EaseOut))
    }
    if (target == null) return text
    val decimals = text.substringAfter('.', "").length
    val pattern = (if (text.contains(',')) "%,." else "%.") + decimals + "f"
    return pattern.format(anim.value.toDouble())
}

/** Tinted icon backgrounds; colours are read from the current theme. */
enum class Tint {
    LAV, SAGE, SAND, ROSE, SKY, NEUTRAL, INK, WHITE;

    val bg: Color get() = when (this) {
        LAV -> C.Lav
        SAGE -> C.Sage
        SAND -> C.Sand
        ROSE -> C.Rose
        SKY -> C.Sky
        NEUTRAL -> C.Surface3
        INK -> C.Ink
        WHITE -> C.Surface
    }
    val fg: Color get() = when (this) {
        LAV -> C.LavInk
        SAGE -> C.SageInk
        SAND -> C.SandInk
        ROSE -> C.RoseInk
        SKY -> C.SkyInk
        NEUTRAL -> C.Text2
        INK -> Color.White
        WHITE -> C.Text
    }
}

fun tintFor(name: String): Tint {
    val all = listOf(Tint.LAV, Tint.SAGE, Tint.SAND, Tint.ROSE, Tint.SKY)
    var h = 0
    for (ch in name) h = (h * 31 + ch.code) and 0x7fffffff
    return all[h % all.size]
}

@Composable
fun IconTile(icon: String, tint: Tint, size: Dp = 44.dp, radius: Dp = 13.dp, iconSize: Dp = 20.dp) {
    Box(Modifier.size(size).clip(RoundedCornerShape(radius)).background(tint.bg), contentAlignment = Alignment.Center) {
        LineIcon(icon, size = iconSize, color = tint.fg)
    }
}

/** Status pill: colour plus a word, never colour alone. */
@Composable
fun StatusPill(text: String, kind: String = "good") {
    val (bg, fg, dot) = when (kind) {
        "good" -> Triple(C.GoodSoft, C.GoodInk, C.Good)
        "warn" -> Triple(C.WarnSoft, C.WarnInk, C.Warn)
        "bad" -> Triple(C.BadSoft, C.Bad, C.Bad)
        "ink" -> Triple(C.Ink2, Color.White, C.Good)
        else -> Triple(C.Surface3, C.Body, Color.Transparent)
    }
    Row(
        Modifier.clip(CircleShape).background(bg).padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (dot != Color.Transparent) Box(Modifier.size(6.dp).clip(CircleShape).background(dot))
        T(text, size = 12.sp, weight = FontWeight.SemiBold, color = fg)
    }
}

/** Pill button. `primary` = black fill (one per view). */
@Composable
fun PillButton(
    text: String,
    modifier: Modifier = Modifier,
    icon: String? = null,
    primary: Boolean = false,
    small: Boolean = false,
    enabled: Boolean = true,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val bg = when {
        primary -> C.Fill
        small -> C.Surface3
        else -> C.Surface
    }
    val fg = when {
        primary -> C.OnFill
        danger -> C.Bad
        else -> C.Text
    }
    Row(
        modifier
            .height(if (small) 36.dp else 50.dp)
            .then(if (!primary && !small) Modifier.shadow(6.dp, CircleShape, ambientColor = Color(0x14171716), spotColor = Color(0x14171716)) else Modifier)
            .clip(CircleShape)
            .background(if (enabled) bg else bg.copy(alpha = 0.5f))
            .pressable(onClick, enabled)
            .padding(horizontal = if (small) 14.dp else 20.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
    ) {
        if (icon != null) LineIcon(icon, size = if (small) 15.dp else 18.dp, color = if (enabled) fg else fg.copy(alpha = 0.5f))
        T(text, size = if (small) 13.sp else 15.sp, weight = FontWeight.SemiBold, color = if (enabled) fg else fg.copy(alpha = 0.5f))
    }
}

/** Segmented control: grey track, white active item. */
@Composable
fun Segmented(options: List<String>, selected: Int, onSelect: (Int) -> Unit, modifier: Modifier = Modifier) {
    Row(modifier.clip(CircleShape).background(C.Track).padding(4.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        options.forEachIndexed { i, label ->
            val active = i == selected
            Box(
                Modifier
                    .weight(1f)
                    .height(36.dp)
                    .clip(CircleShape)
                    .background(if (active) C.Surface else Color.Transparent)
                    .clickable { onSelect(i) },
                contentAlignment = Alignment.Center,
            ) {
                T(label, size = 13.sp, weight = FontWeight.SemiBold, color = if (active) C.Text else C.Body)
            }
        }
    }
}

@Composable
fun Toggle(checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    val x by animateFloatAsState(if (checked) 1f else 0f, tween(FeatherMotion.BASE, easing = FeatherMotion.EaseOut), label = "toggle")
    val view = androidx.compose.ui.platform.LocalView.current
    Box(
        Modifier
            .size(width = 48.dp, height = 28.dp)
            .clip(CircleShape)
            .background(if (checked) C.Fill else C.Track)
            .toggleable(value = checked, enabled = enabled, role = androidx.compose.ui.semantics.Role.Switch) {
                view.haptic()
                onChange(it)
            }
            .padding(3.dp),
    ) {
        Box(
            Modifier
                .padding(start = (20 * x).dp)
                .size(22.dp)
                .shadow(2.dp, CircleShape)
                .clip(CircleShape)
                .background(if (checked) C.OnFill else Color.White),
        )
    }
}

/** A light haptic tick (toggles, selections); [confirm] for a completed action such as Send. */
fun android.view.View.haptic(confirm: Boolean = false) {
    val type = if (confirm && android.os.Build.VERSION.SDK_INT >= 30) android.view.HapticFeedbackConstants.CONFIRM else android.view.HapticFeedbackConstants.CLOCK_TICK
    performHapticFeedback(type)
}

/** Thin progress bar (white on ink by default). */
@Composable
fun Bar(fraction: Float, modifier: Modifier = Modifier, track: Color = C.Ink3, fill: Color = Color.White, height: Dp = 6.dp) {
    val f by animateFloatAsState(fraction.coerceIn(0f, 1f), tween(FeatherMotion.CHART, easing = FeatherMotion.EaseOut), label = "bar")
    Box(modifier.fillMaxWidth().height(height).clip(CircleShape).background(track)) {
        Box(Modifier.fillMaxWidth(f).height(height).clip(CircleShape).background(fill))
    }
}

/** Progress ring. */
@Composable
fun Ring(fraction: Float, size: Dp, stroke: Dp = 8.dp, track: Color = C.Ink3, color: Color = Color.White, content: @Composable () -> Unit = {}) {
    val f by animateFloatAsState(fraction.coerceIn(0f, 1f), tween(FeatherMotion.RING, easing = FeatherMotion.EaseOut), label = "ring")
    Box(Modifier.size(size), contentAlignment = Alignment.Center) {
        Canvas(Modifier.size(size)) {
            val w = stroke.toPx()
            val s = Size(this.size.width - w, this.size.height - w)
            val tl = androidx.compose.ui.geometry.Offset(w / 2, w / 2)
            drawArc(track, 0f, 360f, false, tl, s, style = Stroke(w))
            drawArc(color, -90f, 360f * f, false, tl, s, style = Stroke(w, cap = StrokeCap.Round))
        }
        content()
    }
}

@Composable
fun RowScope.Spacer1() = androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))

@Composable
fun ListRow(
    icon: String,
    tint: Tint,
    title: String,
    subtitle: String? = null,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        IconTile(icon, tint, size = 40.dp, radius = 12.dp, iconSize = 18.dp)
        Column(Modifier.weight(1f)) {
            T(title, size = 15.sp, weight = FontWeight.SemiBold, maxLines = 1)
            if (subtitle != null) T(subtitle, size = 12.5.sp, color = C.Muted, maxLines = 1)
        }
        if (trailing != null) trailing()
    }
}
