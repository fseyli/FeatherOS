package dev.featheros.client.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.featheros.client.ui.theme.*
import dev.featheros.client.ui.theme.FeatherColors
import kotlin.math.roundToInt

/** Feather brand mark: dark ink circle + white wing + teal spine. */
@Composable
fun FeatherBadgeMark(size: Dp = 36.dp) {
    Canvas(modifier = Modifier.size(size)) {
        drawCircle(color = FeatherColors.Ink)
        val w = this.size.width
        val h = this.size.height
        val wing = Path().apply {
            moveTo(w * 0.72f, h * 0.24f)
            cubicTo(w * 0.50f, h * 0.26f, w * 0.34f, h * 0.42f, w * 0.28f, h * 0.64f)
            lineTo(w * 0.22f, h * 0.78f)
            lineTo(w * 0.36f, h * 0.72f)
            cubicTo(w * 0.58f, h * 0.66f, w * 0.74f, h * 0.50f, w * 0.76f, h * 0.28f)
            close()
        }
        drawPath(wing, color = Color.White)
        drawLine(
            color = FeatherColors.Teal,
            start = Offset(w * 0.26f, h * 0.74f),
            end = Offset(w * 0.62f, h * 0.38f),
            strokeWidth = w * 0.06f,
            cap = StrokeCap.Round,
        )
    }
}

/** Standard Feather OS light-mode 22dp rounded card with hairline `#E5E6E1` border. */
@Composable
fun FeatherCard(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(22.dp),
        color = FeatherColors.Surface,
        border = BorderStroke(1.dp, FeatherColors.Line),
        shadowElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(18.dp),
            content = content,
        )
    }
}

/** Pill status chip matching `.chip` in Feather OS web desktop. */
@Composable
fun FeatherChip(
    text: String,
    bg: Color,
    fg: Color,
    dotColor: Color? = null,
) {
    Row(
        modifier = Modifier
            .clip(CircleShape)
            .background(bg)
            .padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        if (dotColor != null) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(dotColor),
            )
        }
        Text(
            text = text,
            color = fg,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}

/** Smooth circular metric gauge for CPU, RAM, and Temp. */
@Composable
fun MetricRing(
    label: String,
    valueText: String,
    fraction: Float,
    color: Color,
    subtext: String,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier.size(78.dp),
        ) {
            Canvas(modifier = Modifier.size(78.dp)) {
                val stroke = 7.dp.toPx()
                val inset = stroke / 2f
                val arcSize = Size(size.width - stroke, size.height - stroke)
                drawArc(
                    color = FeatherColors.LineSoft,
                    startAngle = -90f,
                    sweepAngle = 360f,
                    useCenter = false,
                    topLeft = Offset(inset, inset),
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Round),
                )
                drawArc(
                    color = color,
                    startAngle = -90f,
                    sweepAngle = (fraction.coerceIn(0f, 1f) * 360f).coerceAtLeast(6f),
                    useCenter = false,
                    topLeft = Offset(inset, inset),
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Round),
                )
            }
            Text(
                text = valueText,
                fontSize = 15.sp,
                fontWeight = FontWeight.ExtraBold,
                color = FeatherColors.Ink,
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(label, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = FeatherColors.Ink)
        Text(subtext, fontSize = 10.5.sp, color = FeatherColors.Muted)
    }
}

/** Mini dual-series throughput sparkline for live Rx/Tx network rates. */
@Composable
fun ThroughputSparkline(
    rxHistory: List<Long>,
    txHistory: List<Long>,
    modifier: Modifier = Modifier,
) {
    Canvas(
        modifier = modifier
            .fillMaxWidth()
            .height(54.dp),
    ) {
        val allMax = (rxHistory + txHistory).maxOrNull()?.coerceAtLeast(1024L)?.toFloat() ?: 1024f
        fun drawLineSeries(series: List<Long>, color: Color) {
            if (series.size < 2) return
            val path = Path()
            val stepX = size.width / (series.size - 1).coerceAtLeast(1)
            series.forEachIndexed { idx, value ->
                val x = idx * stepX
                val y = size.height - (value.toFloat() / allMax).coerceIn(0f, 1f) * (size.height - 6.dp.toPx()) - 3.dp.toPx()
                if (idx == 0) path.moveTo(x, y) else path.lineTo(x, y)
            }
            drawPath(
                path = path,
                color = color,
                style = Stroke(width = 2.2.dp.toPx(), cap = StrokeCap.Round),
            )
        }
        drawLine(
            color = FeatherColors.LineSoft,
            start = Offset(0f, size.height - 1f),
            end = Offset(size.width, size.height - 1f),
            strokeWidth = 1.dp.toPx(),
        )
        drawLineSeries(rxHistory, FeatherColors.Teal)
        drawLineSeries(txHistory, FeatherColors.Blue)
    }
}

/** Storage usage horizontal pill bar. */
@Composable
fun UsageBar(
    title: String,
    subtitle: String,
    fraction: Float,
    accent: Color = FeatherColors.Teal,
) {
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = FeatherColors.Ink)
            Text(
                subtitle,
                fontSize = 11.5.sp,
                fontFamily = FontFamily.Monospace,
                color = FeatherColors.Muted,
            )
        }
        Spacer(Modifier.height(6.dp))
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(8.dp)
                .clip(CircleShape)
                .background(FeatherColors.SlateSoft),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(fraction.coerceIn(0.02f, 1f))
                    .height(8.dp)
                    .clip(CircleShape)
                    .background(
                        when {
                            fraction > 0.90f -> FeatherColors.Rose
                            fraction > 0.78f -> FeatherColors.Amber
                            else -> accent
                        },
                    ),
            )
        }
    }
}

fun formatBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return "${kb.roundToInt()} KB"
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format("%.1f MB", mb)
    val gb = mb / 1024.0
    if (gb < 1024.0) return String.format("%.1f GB", gb)
    return String.format("%.2f TB", gb / 1024.0)
}

fun formatSpeed(bps: Long): String = "${formatBytes(bps)}/s"
