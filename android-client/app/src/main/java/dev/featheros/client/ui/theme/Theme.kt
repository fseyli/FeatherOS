package dev.featheros.client.ui.theme

import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import dev.featheros.client.R

/** Geist and Geist Mono (SIL OFL 1.1, bundled from Vercel's `geist` package; see licenses/GEIST-OFL.txt). */
val Geist = FontFamily(
    Font(R.font.geist_regular, FontWeight.Normal),
    Font(R.font.geist_medium, FontWeight.Medium),
    Font(R.font.geist_semibold, FontWeight.SemiBold),
    Font(R.font.geist_bold, FontWeight.Bold),
)

val GeistMono = FontFamily(
    Font(R.font.geist_mono_regular, FontWeight.Normal),
    Font(R.font.geist_mono_medium, FontWeight.Medium),
)

// Older colour names still used by a few screens; they map onto the v3 roles.
val FeatherColors.Ground: Color get() = Bg
val FeatherColors.Subtle: Color get() = Surface2
val FeatherColors.LineSoft: Color get() = Surface3
val FeatherColors.Body: Color get() = Text2
val FeatherColors.RoseTint: Color get() = Rose
val FeatherColors.Teal: Color get() = GoodInk
val FeatherColors.TealSoft: Color get() = Sage
val FeatherColors.Blue: Color get() = SkyInk
val FeatherColors.SlateSoft: Color get() = Surface3
val FeatherColors.RoseSoft: Color get() = BadSoft
val FeatherColors.Amber: Color get() = Warn

private fun scheme(p: FeatherPalette, dark: Boolean) = if (dark) {
    darkColorScheme(
        primary = p.fill, onPrimary = p.onFill, background = p.bg, onBackground = p.text,
        surface = p.surface, onSurface = p.text, surfaceVariant = p.surface2, onSurfaceVariant = p.text2,
        outline = p.line, outlineVariant = p.surface3, error = p.bad, onError = Color.White,
        errorContainer = p.badSoft, onErrorContainer = p.bad, secondary = p.goodInk, tertiary = p.skyInk,
    )
} else {
    lightColorScheme(
        primary = p.fill, onPrimary = p.onFill, background = p.bg, onBackground = p.text,
        surface = p.surface, onSurface = p.text, surfaceVariant = p.surface2, onSurfaceVariant = p.text2,
        outline = p.line, outlineVariant = p.surface3, error = p.bad, onError = Color.White,
        errorContainer = p.badSoft, onErrorContainer = p.bad, secondary = p.goodInk, tertiary = p.skyInk,
    )
}

private val FeatherTypography = Typography(
    headlineLarge = TextStyle(fontFamily = Geist, fontWeight = FontWeight.SemiBold, fontSize = 34.sp, letterSpacing = (-1.0).sp),
    headlineMedium = TextStyle(fontFamily = Geist, fontWeight = FontWeight.SemiBold, fontSize = 24.sp, letterSpacing = (-0.5).sp),
    titleLarge = TextStyle(fontFamily = Geist, fontWeight = FontWeight.SemiBold, fontSize = 18.sp, letterSpacing = (-0.2).sp),
    titleMedium = TextStyle(fontFamily = Geist, fontWeight = FontWeight.SemiBold, fontSize = 15.sp),
    bodyLarge = TextStyle(fontFamily = Geist, fontSize = 16.sp),
    bodyMedium = TextStyle(fontFamily = Geist, fontSize = 14.sp),
    labelLarge = TextStyle(fontFamily = Geist, fontWeight = FontWeight.SemiBold, fontSize = 14.sp),
    labelMedium = TextStyle(fontFamily = Geist, fontWeight = FontWeight.SemiBold, fontSize = 12.sp),
)

/** Light by default; [dark] switches every v3 colour (see FeatherTokens.kt). */
@Composable
fun FeatherTheme(dark: Boolean = false, content: @Composable () -> Unit) {
    // Status and navigation bar icons follow the app's theme, not the phone's.
    val view = androidx.compose.ui.platform.LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            (view.context as? android.app.Activity)?.window?.let { w ->
                androidx.core.view.WindowCompat.getInsetsController(w, view).apply {
                    isAppearanceLightStatusBars = !dark
                    isAppearanceLightNavigationBars = !dark
                }
            }
        }
    }
    val palette = if (dark) FeatherDark else FeatherLight
    SideEffect { FeatherColors.palette = palette }
    FeatherColors.palette = palette
    MaterialTheme(colorScheme = scheme(palette, dark), typography = FeatherTypography, content = content)
}

/** Light, dark, or the same as the phone ("system"); saved on the phone. */
object AppTheme {
    private const val KEY = "theme"
    var choice by androidx.compose.runtime.mutableStateOf("system")
        private set

    fun load(store: dev.featheros.client.security.TokenStore) {
        choice = store.getText(KEY) ?: "system"
    }

    fun set(store: dev.featheros.client.security.TokenStore, value: String) {
        store.setText(KEY, if (value == "system") null else value)
        choice = value
    }

    @Composable
    fun isDark(): Boolean = when (choice) {
        "dark" -> true
        "light" -> false
        else -> androidx.compose.foundation.isSystemInDarkTheme()
    }
}
