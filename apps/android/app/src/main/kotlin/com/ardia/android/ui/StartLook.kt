package com.ardia.android.ui

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.ardia.design.BrandPalette
import com.ardia.design.IncognitoPalette
import com.ardia.design.LookRgb
import com.ardia.design.ProfileLook
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

object StartLayout {
    val control = 48.dp
    val plusWidth = 77.dp
    val side = 24.dp
    val maxBarWidth = 720.dp
    val logoSide = 128.dp
    val circleGlyph = 19.2.dp
    val plusGlyph = 22.4.dp
    val dragReach = 180.dp
    const val LOGO_CORNER = 0.225f
    const val DRAG_FOLLOW = 0.72f
    const val DRAG_TILT = 10f
    const val DRAG_LIFT = 1.05f
    const val LOGO_PRESSED_ALPHA = 0.85f
    const val GLYPH_PRESSED_ALPHA = 0.35f
    const val CONTENT_SCALE = 0.96f
    const val RISE_MS = 280
    const val REDUCED_MS = 200
    val logoFill = BrandPalette.iconCream
    private val restingGap = 21.5.dp
    private val buttonNavigationInset = 32.dp
    private val buttonNavigationGap = 8.dp
    private val gestureNavigationGap = 4.dp

    fun barCenterFromBottom(navigationInset: Dp): Dp {
        val resting = restingGap + control / 2
        if (navigationInset <= 0.dp) return resting
        val gap = if (navigationInset > buttonNavigationInset) buttonNavigationGap else gestureNavigationGap
        return maxOf(resting, navigationInset + gap + control / 2)
    }
}

private data class StartTone(val hueShift: Double, val saturation: Double, val lightness: Double)

private val lightTones = listOf(StartTone(-0.05, 0.3, 0.7), StartTone(0.0, 0.28, 0.6), StartTone(0.05, 0.32, 0.5))

private val darkTones = listOf(StartTone(-0.06, 0.34, 0.15), StartTone(0.0, 0.3, 0.1), StartTone(0.05, 0.42, 0.19))

private const val NEUTRAL_SATURATION = 0.05
private const val NEUTRAL_THEME = 0.12
private const val PLATE_SATURATION_GAIN = 1.65
private const val PLATE_LIGHT_LIGHTNESS = 0.77
private const val PLATE_DARK_WHITE = 0.12f
private const val PLATE_UNDER_SHARE = 0.7f

private val incognitoStops = IncognitoPalette.startStops

private fun hslOf(color: Color) = LookRgb(color.red.toDouble(), color.green.toDouble(), color.blue.toDouble()).hsl

private fun toned(hue: Double, tone: StartTone, neutral: Boolean): Color {
    val turned = ((hue + tone.hueShift) % 1.0 + 1.0) % 1.0
    return LookRgb.fromHsl(turned, if (neutral) NEUTRAL_SATURATION else tone.saturation, tone.lightness).color
}

fun startGradient(look: ProfileLook, dark: Boolean, incognito: Boolean): List<Color> {
    if (incognito) return incognitoStops
    val tones = if (dark) darkTones else lightTones
    if (look.showsTheme(dark, themed = true)) {
        val theme = look.backdropColors(dark, themed = true)
        val picks = listOf(theme.first(), look.swatchColor, theme.last()).map(::hslOf)
        return picks.mapIndexed { at, hsl -> toned(hsl.hue, tones[at].copy(hueShift = 0.0), hsl.saturation < NEUTRAL_THEME) }
    }
    val hue = hslOf(look.swatchColor).hue
    return tones.map { toned(hue, it, look.isNeutral) }
}

fun startGradientBrush(stops: List<Color>, size: Size): Brush {
    val width = size.width
    val height = size.height
    if (width <= 0f || height <= 0f) return Brush.verticalGradient(stops)
    val angle = Math.PI - atan2(width.toDouble(), height.toDouble())
    val direction = Offset(sin(angle).toFloat(), -cos(angle).toFloat())
    val half = (abs(width * direction.x) + abs(height * direction.y)) / 2f
    val center = Offset(width / 2f, height / 2f)
    return Brush.linearGradient(stops, start = center - direction * half, end = center + direction * half)
}

fun startPlate(stops: List<Color>, dark: Boolean, incognito: Boolean): Color {
    val under = lerp(stops[1], stops.last(), PLATE_UNDER_SHARE)
    if (dark || incognito) return Color.White.copy(alpha = PLATE_DARK_WHITE).compositeOver(under)
    val hsl = hslOf(under)
    return LookRgb.fromHsl(hsl.hue, min(1.0, hsl.saturation * PLATE_SATURATION_GAIN), max(hsl.lightness, PLATE_LIGHT_LIGHTNESS)).color
}

fun startInk(dark: Boolean, incognito: Boolean): Color = if (dark || incognito) Color.White else Color.Black

object StartGlyphs {
    val archive by lazy {
        material(
            "archive",
            "M480-560q-17 0-28.5 11.5T440-520v128l-36-36q-11-11-28-11t-28 11q-11 11-11 28t11 28l104 104q12 12 28 12t28-12l104-104q11-11 11-28t-11-28q-11-11-28-11t-28 11l-36 36v-128q0-17-11.5-28.5T480-560Zm-280-80v440h560v-440H200Zm0 520q-33 0-56.5-23.5T120-200v-499q0-14 4.5-27t13.5-24l50-61q11-14 27.5-21.5T250-840h460q18 0 34.5 7.5T772-811l50 61q9 11 13.5 24t4.5 27v499q0 33-23.5 56.5T760-120H200Zm16-600h528l-34-40H250l-34 40Zm264 300Z",
        )
    }
    val tabs by lazy {
        material(
            "tab",
            "M160-240h640v-320H560q-17 0-28.5-11.5T520-600v-120H160v480Zm0 80q-33 0-56.5-23.5T80-240v-480q0-33 23.5-56.5T160-800h640q33 0 56.5 23.5T880-720v480q0 33-23.5 56.5T800-160H160Zm0-80v-480 480Z",
        )
    }
    val settings by lazy {
        material(
            "settings",
            "M433-80q-27 0-46.5-18T363-142l-9-66q-13-5-24.5-12T307-235l-62 26q-25 11-50 2t-39-32l-47-82q-14-23-8-49t27-43l53-40q-1-7-1-13.5v-27q0-6.5 1-13.5l-53-40q-21-17-27-43t8-49l47-82q14-23 39-32t50 2l62 26q11-8 23-15t24-12l9-66q4-26 23.5-44t46.5-18h94q27 0 46.5 18t23.5 44l9 66q13 5 24.5 12t22.5 15l62-26q25-11 50-2t39 32l47 82q14 23 8 49t-27 43l-53 40q1 7 1 13.5v27q0 6.5-2 13.5l53 40q21 17 27 43t-8 49l-48 82q-14 23-39 32t-50-2l-60-26q-11 8-23 15t-24 12l-9 66q-4 26-23.5 44T527-80h-94Zm7-80h79l14-106q31-8 57.5-23.5T639-327l99 41 39-68-86-65q5-14 7-29.5t2-31.5q0-16-2-31.5t-7-29.5l86-65-39-68-99 42q-22-23-48.5-38.5T533-694l-13-106h-79l-14 106q-31 8-57.5 23.5T321-633l-99-41-39 68 86 64q-5 15-7 30t-2 32q0 16 2 31t7 30l-86 65 39 68 99-42q22 23 48.5 38.5T427-266l13 106Zm42-180q58 0 99-41t41-99q0-58-41-99t-99-41q-59 0-99.5 41T342-480q0 58 40.5 99t99.5 41Zm-2-140Z",
        )
    }
    val add by lazy {
        material(
            "add",
            "M440-440H240q-17 0-28.5-11.5T200-480q0-17 11.5-28.5T240-520h200v-200q0-17 11.5-28.5T480-760q17 0 28.5 11.5T520-720v200h200q17 0 28.5 11.5T760-480q0 17-11.5 28.5T720-440H520v200q0 17-11.5 28.5T480-200q-17 0-28.5-11.5T440-240v-200Z",
        )
    }
    val laptop by lazy {
        material(
            "laptop_mac",
            "M80-160q-33 0-56.5-23.5T0-240h160q-33 0-56.5-23.5T80-320v-440q0-33 23.5-56.5T160-840h640q33 0 56.5 23.5T880-760v440q0 33-23.5 56.5T800-240h160q0 33-23.5 56.5T880-160H80Zm400-40q17 0 28.5-11.5T520-240q0-17-11.5-28.5T480-280q-17 0-28.5 11.5T440-240q0 17 11.5 28.5T480-200ZM160-320h640v-440H160v440Zm0 0v-440 440Z",
        )
    }

    private fun material(name: String, path: String): ImageVector =
        ImageVector.Builder(name = name, defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 960f, viewportHeight = 960f)
            .addGroup(translationY = 960f)
            .addPath(pathData = addPathNodes(path), fill = SolidColor(Color.Black))
            .clearGroup()
            .build()
}
