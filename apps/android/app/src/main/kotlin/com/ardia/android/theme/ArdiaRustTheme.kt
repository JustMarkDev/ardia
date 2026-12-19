package com.ardia.android.theme

import android.content.Context
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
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
import androidx.compose.runtime.remember
import com.ardia.design.LocalArdiaDarkTheme
import com.ardia.design.LocalProfileLook
import com.ardia.design.LocalReduceMotion
import com.ardia.design.LookRgb
import com.ardia.design.ProfileLook
import com.ardia.design.SystemAccessibility
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.StoredTheme
import com.ardia.mobile.ViewProfile
import com.ardia.mobile.ownTheme
import com.ardia.mobile.spaceTheme

@Immutable
data class ThemeChoice(
    val color: String?,
    val wallpaperColors: Boolean?,
    val scheme: String,
    val material: Boolean = true,
    val customTheme: String? = null,
    val presetThemes: String? = null,
    val barMatchesPage: Boolean = true,
    val barTint: String = "none",
    val tintsNewTabMenu: Boolean = false,
)

const val FALLBACK_SEED = "ardia"

fun appearanceOf(values: Map<SettingKey, SettingValue>): ThemeChoice {
    fun text(key: SettingKey) = (values[key] as? SettingValue.Text)?.v1
    fun flag(key: SettingKey) = (values[key] as? SettingValue.Bool)?.v1
    return ThemeChoice(
        color = text(SettingKey.COLOR),
        wallpaperColors = flag(SettingKey.DYNAMIC_COLORS),
        scheme = text(SettingKey.SCHEME_CHOICE) ?: "matchMac",
        material = materialYouOn(values),
        customTheme = text(SettingKey.CUSTOM_THEME),
        presetThemes = text(SettingKey.PRESET_THEMES),
        barMatchesPage = flag(SettingKey.BAR_MATCHES_PAGE) ?: true,
        barTint = text(SettingKey.BAR_TINT) ?: "none",
        tintsNewTabMenu = flag(SettingKey.TINT_NEW_TAB_MENU) ?: false,
    )
}

@Immutable
data class SyncedLook(val space: ViewProfile?, val macAppearance: String?)

fun ThemeChoice.ownThemeAt(appDark: Boolean): StoredTheme? = ownTheme(color, customTheme, presetThemes, material, appDark)

fun SyncedLook.themeAt(appDark: Boolean): StoredTheme? = space?.theme?.let { spaceTheme(it, appDark) }

fun ThemeChoice.themeAt(appDark: Boolean, synced: SyncedLook?): StoredTheme? =
    if (color != null) ownThemeAt(appDark) else synced?.themeAt(appDark)

fun ThemeChoice.appliedDark(synced: SyncedLook?, systemDark: Boolean): Boolean {
    val chosen = when (scheme) {
        "light" -> false
        "dark" -> true
        "matchMac" -> mapOf("light" to false, "dark" to true)[synced?.macAppearance]
        else -> null
    }
    if (chosen != null) return themeAt(chosen, synced)?.shownDark ?: chosen
    val light = themeAt(false, synced)?.shownDark
    return if (light != null && light == themeAt(true, synced)?.shownDark) light else systemDark
}

fun lookOf(choice: ThemeChoice, theme: StoredTheme?, synced: SyncedLook? = null): ProfileLook {
    theme?.let { return ProfileLook.of(it.accent, it.palette, it.darkPalette) }
    val space = synced?.space?.takeIf { choice.color == null } ?: return ProfileLook.forApp(choice.color, syncEnabled = false)
    return ProfileLook.forApp(null, syncEnabled = true, profileColor = space.color, profileThemeColors = space.theme?.colors.orEmpty(), profileDarkThemeColors = space.theme?.darkColors)
}

fun ThemeChoice.usesWallpaper(): Boolean = wallpaperColors ?: (color == null || color !in SeededSchemes.all || color == FALLBACK_SEED)

private val defaultLightScheme = lightColorScheme(
    primary = Color(0xFF35693E),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFB7F1BA),
    onPrimaryContainer = Color(0xFF1C5128),
    secondary = Color(0xFF516351),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFD4E8D1),
    onSecondaryContainer = Color(0xFF3A4B3A),
    tertiary = Color(0xFF39656D),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFBDEAF3),
    onTertiaryContainer = Color(0xFF1F4D54),
    error = Color(0xFFBA1A1A),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF93000A),
    background = Color(0xFFF7FBF2),
    onBackground = Color(0xFF181D18),
    surface = Color(0xFFF7FBF2),
    onSurface = Color(0xFF181D18),
    surfaceVariant = Color(0xFFDDE5D9),
    onSurfaceVariant = Color(0xFF424941),
    outline = Color(0xFF727970),
    outlineVariant = Color(0xFFC1C9BE),
    scrim = Color(0xFF000000),
    inverseSurface = Color(0xFF2D322C),
    inverseOnSurface = Color(0xFFEEF2EA),
    inversePrimary = Color(0xFF9CD49F),
    surfaceDim = Color(0xFFD7DBD3),
    surfaceBright = Color(0xFFF7FBF2),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF1F5EC),
    surfaceContainer = Color(0xFFEBEFE7),
    surfaceContainerHigh = Color(0xFFE5E9E1),
    surfaceContainerHighest = Color(0xFFE0E4DB),
)

private val defaultDarkScheme = darkColorScheme(
    primary = Color(0xFF9CD49F),
    onPrimary = Color(0xFF003914),
    primaryContainer = Color(0xFF1C5128),
    onPrimaryContainer = Color(0xFFB7F1BA),
    secondary = Color(0xFFB8CCB6),
    onSecondary = Color(0xFF243425),
    secondaryContainer = Color(0xFF3A4B3A),
    onSecondaryContainer = Color(0xFFD4E8D1),
    tertiary = Color(0xFFA1CED7),
    onTertiary = Color(0xFF00363D),
    tertiaryContainer = Color(0xFF1F4D54),
    onTertiaryContainer = Color(0xFFBDEAF3),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
    background = Color(0xFF101510),
    onBackground = Color(0xFFE0E4DB),
    surface = Color(0xFF101510),
    onSurface = Color(0xFFE0E4DB),
    surfaceVariant = Color(0xFF424941),
    onSurfaceVariant = Color(0xFFC1C9BE),
    outline = Color(0xFF8B9389),
    outlineVariant = Color(0xFF424941),
    scrim = Color(0xFF000000),
    inverseSurface = Color(0xFFE0E4DB),
    inverseOnSurface = Color(0xFF2D322C),
    inversePrimary = Color(0xFF35693E),
    surfaceDim = Color(0xFF101510),
    surfaceBright = Color(0xFF363A35),
    surfaceContainerLowest = Color(0xFF0B0F0B),
    surfaceContainerLow = Color(0xFF181D18),
    surfaceContainer = Color(0xFF1C211C),
    surfaceContainerHigh = Color(0xFF262B26),
    surfaceContainerHighest = Color(0xFF313630),
)

private fun Map<String, Long>.role(name: String, fallback: Color): Color = get(name)?.let { Color(it) } ?: fallback

private fun seeded(roles: Map<String, Long>, dark: Boolean): ColorScheme {
    val base = if (dark) defaultDarkScheme else defaultLightScheme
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
        return if (dark) defaultDarkScheme else defaultLightScheme
    }
    val preset = SeededSchemes.all[choice.color] ?: return if (dark) defaultDarkScheme else defaultLightScheme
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

private const val NEUTRAL_SATURATION = 0.12
private const val TEXT_CONTRAST = 4.5
private const val LIGHT_TINT_SHARE = 0.15f
private const val DARK_TINT_SHARE = 0.24f
private const val MENU_TINT_SHARE = 0.12f
private const val PAGE_DARK_LUMINANCE = 0.18

private fun legible(color: LookRgb, behind: LookRgb, toward: LookRgb): LookRgb {
    var amount = 0.0
    var candidate = color
    while (candidate.contrast(behind) < TEXT_CONTRAST && amount < 1.0) {
        amount += 0.05
        candidate = color.mixed(toward, amount)
    }
    return candidate
}

private fun Color.lookRgb() = LookRgb(red.toDouble(), green.toDouble(), blue.toDouble())

fun inverseActionOn(action: Color, inverseSurface: Color): Color {
    val behind = inverseSurface.lookRgb()
    val toward = readableOn(behind)
    val shown = legible(action.lookRgb(), behind, toward).snapped
    return (if (shown.contrast(behind) >= TEXT_CONTRAST) shown else toward).color
}

fun ColorScheme.withLegibleInverse(): ColorScheme = copy(
    inversePrimary = inverseActionOn(inversePrimary, inverseSurface),
    inverseOnSurface = inverseActionOn(inverseOnSurface, inverseSurface),
)

fun accentOf(own: StoredTheme?, look: ProfileLook, dark: Boolean): String = (if (dark) own?.darkAccent else null) ?: own?.accent ?: look.swatchColor.lookRgb().hexString

private fun readableOn(fill: LookRgb): LookRgb = if (fill.contrast(LookRgb.white) >= fill.contrast(LookRgb.black)) LookRgb.white else LookRgb.black

fun classicScheme(accentHex: String, look: ProfileLook, dark: Boolean): ColorScheme {
    val base = if (dark) darkColorScheme() else lightColorScheme()
    val canvas = look.windowTint(dark).first().lookRgb()
    val label = if (dark) LookRgb.white else LookRgb.black
    val toward = if (dark) LookRgb.white else LookRgb.black
    val accent = LookRgb.parse(accentHex) ?: canvas
    val neutral = accent.hsl.saturation < NEUTRAL_SATURATION
    val primary = legible(if (neutral) accent.greyed else accent, canvas, toward)
    val lift = if (dark) LookRgb.white else LookRgb.black
    fun raised(amount: Double) = canvas.mixed(lift, amount).color
    return base.copy(
        primary = primary.color,
        onPrimary = readableOn(primary).color,
        primaryContainer = canvas.mixed(accent, if (dark) 0.35 else 0.22).color,
        onPrimaryContainer = label.color,
        inversePrimary = accent.color,
        secondary = primary.color,
        onSecondary = readableOn(primary).color,
        secondaryContainer = canvas.mixed(accent, 0.16).color,
        onSecondaryContainer = label.color,
        tertiary = primary.color,
        onTertiary = readableOn(primary).color,
        tertiaryContainer = canvas.mixed(accent, if (dark) 0.35 else 0.22).color,
        onTertiaryContainer = label.color,
        background = canvas.color,
        onBackground = label.color,
        surface = canvas.color,
        onSurface = label.color,
        surfaceVariant = raised(0.1),
        onSurfaceVariant = label.mixed(canvas, 0.38).color,
        surfaceTint = primary.color,
        outline = label.mixed(canvas, 0.55).color,
        outlineVariant = label.mixed(canvas, 0.8).color,
        surfaceBright = canvas.mixed(LookRgb.white, if (dark) 0.12 else 0.6).color,
        surfaceDim = canvas.mixed(LookRgb.black, if (dark) 0.3 else 0.08).color,
        surfaceContainerLowest = canvas.mixed(if (dark) LookRgb.black else LookRgb.white, if (dark) 0.4 else 1.0).color,
        surfaceContainerLow = canvas.mixed(LookRgb.white, if (dark) 0.03 else 0.7).color,
        surfaceContainer = canvas.mixed(LookRgb.white, if (dark) 0.07 else 0.45).color,
        surfaceContainerHigh = raised(if (dark) 0.12 else 0.05),
        surfaceContainerHighest = raised(if (dark) 0.17 else 0.09),
    )
}

@Immutable
data class BarLook(val scheme: ColorScheme? = null, val tint: Color? = null, val plusTint: Color? = null, val menuTint: Color? = null)

private fun spaceTint(look: ProfileLook, dark: Boolean): Color? =
    if (look.isNeutral) null else look.swatchColor.copy(alpha = if (dark) DARK_TINT_SHARE else LIGHT_TINT_SHARE)

fun barLookOf(choice: ThemeChoice, own: StoredTheme?, look: ProfileLook, dark: Boolean, incognito: Boolean, pageTone: Int?): BarLook {
    if (choice.material) return BarLook()
    val tone = pageTone?.takeIf { choice.barMatchesPage && !incognito }?.let { Color(it) }
    val scheme = tone?.let {
        it.lookRgb().luminance.let { luminance -> classicScheme(accentOf(own, look, luminance < PAGE_DARK_LUMINANCE), look, luminance < PAGE_DARK_LUMINANCE) }.copy(surfaceContainer = it.copy(alpha = 1f))
    }
    val tint = if (incognito) null else spaceTint(look, tone?.let { it.lookRgb().luminance < PAGE_DARK_LUMINANCE } ?: dark)
    return BarLook(
        scheme = scheme,
        tint = tint.takeIf { choice.barTint == "bar" },
        plusTint = tint.takeIf { choice.barTint == "plus" },
        menuTint = if (incognito || !choice.tintsNewTabMenu || look.isNeutral) null else look.swatchColor.copy(alpha = MENU_TINT_SHARE),
    )
}

val LocalAppDark = staticCompositionLocalOf { false }

val LocalMaterialDesign = staticCompositionLocalOf { true }

val LocalBarLook = staticCompositionLocalOf { BarLook() }

val LocalShownTheme = staticCompositionLocalOf<StoredTheme?> { null }

val LocalSyncedLook = staticCompositionLocalOf<SyncedLook?> { null }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun ArdiaRustTheme(choice: ThemeChoice, synced: SyncedLook? = null, incognito: Boolean = false, pageTone: Int? = null, content: @Composable () -> Unit) {
    val context = LocalContext.current
    val reduceMotion = LocalReduceMotion.current || remember(context) { SystemAccessibility.reduceMotion(context) }
    val system = isSystemInDarkTheme()
    val applied = remember(choice, synced, system) { choice.appliedDark(synced, system) }
    val own = remember(choice, synced, applied) { choice.themeAt(applied, synced) }
    val dark = incognito || applied
    val look = remember(choice, own, synced) { lookOf(choice, own, synced) }
    val scheme = remember(context, choice, own, look, dark, incognito) {
        val base = if (choice.material) schemeFor(context, choice, dark) else classicScheme(accentOf(own, look, dark), look, dark)
        (if (incognito) base.incognito() else base).withLegibleInverse()
    }
    val bar = remember(choice, own, look, dark, incognito, pageTone) {
        barLookOf(choice, own, look, dark, incognito, pageTone)
    }
    val motionScheme = remember { MotionScheme.expressive() }
    CompositionLocalProvider(
        LocalAppDark provides dark,
        LocalArdiaDarkTheme provides dark,
        LocalReduceMotion provides reduceMotion,
        LocalProfileLook provides look,
        LocalMaterialDesign provides choice.material,
        LocalBarLook provides bar,
        LocalShownTheme provides own,
        LocalSyncedLook provides synced,
    ) {
        MaterialExpressiveTheme(
            colorScheme = scheme,
            typography = MaterialType.typography,
            motionScheme = motionScheme,
            content = content,
        )
    }
}
