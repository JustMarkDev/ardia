package com.ardia.android.theme

import android.content.Context
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import com.ardia.design.LocalArdiaDarkTheme
import com.ardia.design.LocalProfileLook
import com.ardia.design.ProfileLook

@Immutable
data class ThemeChoice(val color: String?, val wallpaperColors: Boolean?, val scheme: String)

const val FALLBACK_SEED = "ardia"

fun ThemeChoice.usesWallpaper(): Boolean = wallpaperColors ?: (color == null || color !in SeededSchemes.all || color == FALLBACK_SEED)

fun ThemeChoice.isDark(system: Boolean): Boolean = when (scheme) {
    "light" -> false
    "dark" -> true
    else -> system
}

private fun Map<String, Long>.role(name: String, fallback: Color): Color = get(name)?.let { Color(it) } ?: fallback

private fun seeded(roles: Map<String, Long>, dark: Boolean): ColorScheme {
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = roles.role("primary", base.primary),
        onPrimary = roles.role("onPrimary", base.onPrimary),
        primaryContainer = roles.role("primaryContainer", base.primaryContainer),
        onPrimaryContainer = roles.role("onPrimaryContainer", base.onPrimaryContainer),
        inversePrimary = roles.role("inversePrimary", base.inversePrimary),
        secondary = roles.role("secondary", base.secondary),
        onSecondary = roles.role("onSecondary", base.onSecondary),
        secondaryContainer = roles.role("secondaryContainer", base.secondaryContainer),
        onSecondaryContainer = roles.role("onSecondaryContainer", base.onSecondaryContainer),
        tertiary = roles.role("tertiary", base.tertiary),
        onTertiary = roles.role("onTertiary", base.onTertiary),
        tertiaryContainer = roles.role("tertiaryContainer", base.tertiaryContainer),
        onTertiaryContainer = roles.role("onTertiaryContainer", base.onTertiaryContainer),
        background = roles.role("background", base.background),
        onBackground = roles.role("onBackground", base.onBackground),
        surface = roles.role("surface", base.surface),
        onSurface = roles.role("onSurface", base.onSurface),
        surfaceVariant = roles.role("surfaceVariant", base.surfaceVariant),
        onSurfaceVariant = roles.role("onSurfaceVariant", base.onSurfaceVariant),
        surfaceTint = roles.role("surfaceTint", base.surfaceTint),
        inverseSurface = roles.role("inverseSurface", base.inverseSurface),
        inverseOnSurface = roles.role("inverseOnSurface", base.inverseOnSurface),
        error = roles.role("error", base.error),
        onError = roles.role("onError", base.onError),
        errorContainer = roles.role("errorContainer", base.errorContainer),
        onErrorContainer = roles.role("onErrorContainer", base.onErrorContainer),
        outline = roles.role("outline", base.outline),
        outlineVariant = roles.role("outlineVariant", base.outlineVariant),
        scrim = roles.role("scrim", base.scrim),
        surfaceBright = roles.role("surfaceBright", base.surfaceBright),
        surfaceContainer = roles.role("surfaceContainer", base.surfaceContainer),
        surfaceContainerHigh = roles.role("surfaceContainerHigh", base.surfaceContainerHigh),
        surfaceContainerHighest = roles.role("surfaceContainerHighest", base.surfaceContainerHighest),
        surfaceContainerLow = roles.role("surfaceContainerLow", base.surfaceContainerLow),
        surfaceContainerLowest = roles.role("surfaceContainerLowest", base.surfaceContainerLowest),
        surfaceDim = roles.role("surfaceDim", base.surfaceDim),
    )
}

fun schemeFor(context: Context, choice: ThemeChoice, dark: Boolean): ColorScheme {
    if (choice.usesWallpaper()) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) return if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        val fallback = SeededSchemes.all.getValue(FALLBACK_SEED)
        return seeded(if (dark) fallback.dark else fallback.light, dark)
    }
    val preset = SeededSchemes.all[choice.color] ?: SeededSchemes.all.getValue("plum")
    return seeded(if (dark) preset.dark else preset.light, dark)
}

object IncognitoInk {
    val sheet = Color(0xFF151517)
    val card = Color(0xFF1C1D22)
    val cardRaised = Color(0xFF2A2B31)
    val backdropTop = Color(0xFF1A1A1E)
    val backdropBottom = Color(0xFF0E0E10)
}

fun ColorScheme.incognito(): ColorScheme = copy(
    surface = IncognitoInk.sheet,
    surfaceContainer = IncognitoInk.card,
    surfaceContainerHigh = IncognitoInk.cardRaised,
    background = IncognitoInk.sheet,
)

object MaterialType {
    val displaySmall = TextStyle(fontSize = 36.sp, lineHeight = 44.sp, fontWeight = FontWeight.Normal)
    val headlineMedium = TextStyle(fontSize = 28.sp, lineHeight = 36.sp, fontWeight = FontWeight.Normal)
    val headlineSmall = TextStyle(fontSize = 24.sp, lineHeight = 32.sp, fontWeight = FontWeight.Normal)
    val titleLarge = TextStyle(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.Normal)
    val titleMedium = TextStyle(fontSize = 16.sp, lineHeight = 24.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.15.sp)
    val titleSmall = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.1.sp)
    val bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 24.sp, fontWeight = FontWeight.Normal, letterSpacing = 0.5.sp)
    val bodyMedium = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Normal, letterSpacing = 0.25.sp)
    val bodySmall = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.Normal, letterSpacing = 0.4.sp)
    val labelLarge = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.1.sp)
    val labelMedium = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.5.sp)
    val labelSmall = TextStyle(fontSize = 11.sp, lineHeight = 16.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.5.sp)

    val typography = Typography(
        displaySmall = displaySmall,
        headlineMedium = headlineMedium,
        headlineSmall = headlineSmall,
        titleLarge = titleLarge,
        titleMedium = titleMedium,
        titleSmall = titleSmall,
        bodyLarge = bodyLarge,
        bodyMedium = bodyMedium,
        bodySmall = bodySmall,
        labelLarge = labelLarge,
        labelMedium = labelMedium,
        labelSmall = labelSmall,
    )
}

val LocalAppDark = staticCompositionLocalOf { false }

@Composable
fun ArdiaRustTheme(choice: ThemeChoice, incognito: Boolean = false, content: @Composable () -> Unit) {
    val context = LocalContext.current
    val dark = incognito || choice.isDark(isSystemInDarkTheme())
    val base = schemeFor(context, choice, dark)
    val scheme = if (incognito) base.incognito() else base
    val look = ProfileLook.forApp(choice.color, syncEnabled = false)
    CompositionLocalProvider(LocalAppDark provides dark, LocalArdiaDarkTheme provides dark, LocalProfileLook provides look) {
        MaterialTheme(colorScheme = scheme, typography = MaterialType.typography, content = content)
    }
}
