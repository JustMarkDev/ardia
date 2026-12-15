package com.ardia.design

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color

object NeutralScale {
    val text = adaptive(Color.Black, Color.White)
    val subtle = adaptive(Color.Black.copy(alpha = 0.05f), Color.White.copy(alpha = 0.07f))
    val fill = adaptive(Color.Black.copy(alpha = 0.06f), Color.White.copy(alpha = 0.1f))
    val hover = adaptive(Color.Black.copy(alpha = 0.09f), Color.White.copy(alpha = 0.14f))
    val pressed = adaptive(Color.Black.copy(alpha = 0.12f), Color.White.copy(alpha = 0.18f))
    val border = adaptive(Color.Black.copy(alpha = 0.14f), Color.White.copy(alpha = 0.12f))
    val selected = adaptive(ardiaColor(0x0F182C, 0.08f), Color.White.copy(alpha = 0.22f))

    val steps: List<Pair<String, AdaptiveColor>> = listOf(
        "text" to text,
        "subtle" to subtle,
        "fill" to fill,
        "hover" to hover,
        "pressed" to pressed,
        "border" to border,
        "selected" to selected,
    )
}

@Immutable
data class SemanticColors(
    val text: Color,
    val supporting: Color,
    val icon: Color,
    val panel: Color,
    val field: Color,
    val border: Color,
    val rest: Color,
    val hover: Color,
    val pressed: Color,
    val accent: Color,
    val success: Color,
    val destructive: Color,
) {
    val roles: List<Pair<String, Color>>
        get() = listOf(
            "Text" to text,
            "Supporting" to supporting,
            "Icon" to icon,
            "Panel" to panel,
            "Field" to this.field,
            "Border" to border,
            "Rest" to rest,
            "Hover" to hover,
            "Pressed" to pressed,
            "Accent" to accent,
            "Success" to success,
            "Destructive" to destructive,
        )

    companion object {
        fun from(scheme: ColorScheme, dark: Boolean): SemanticColors = SemanticColors(
            text = scheme.onSurface,
            supporting = scheme.onSurfaceVariant,
            icon = scheme.onSurfaceVariant,
            panel = scheme.surfaceContainerHigh,
            field = scheme.surfaceContainerHighest,
            border = scheme.outlineVariant,
            rest = NeutralScale.fill.resolve(dark),
            hover = NeutralScale.hover.resolve(dark),
            pressed = NeutralScale.pressed.resolve(dark),
            accent = scheme.primary,
            success = SystemPalette.green.resolve(dark),
            destructive = scheme.error,
        )

        val current: SemanticColors
            @Composable @ReadOnlyComposable get() = from(MaterialTheme.colorScheme, LocalArdiaDarkTheme.current)
    }
}
