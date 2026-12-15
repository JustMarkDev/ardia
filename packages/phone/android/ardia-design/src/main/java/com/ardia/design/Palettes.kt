package com.ardia.design

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color

object BrandPalette {
    val iconCream = Color(0xFFF8F3E1)
    val plumTop = Color(0xFFC687A2)
    val plumBottom = Color(0xFFB67490)
    val scrim = Color(0x40000000)
}

object ReaderPalette {
    val lightPage = Color(0xFFFFFFFF)
    val lightInk = Color(0xFF1C1C1E)
    val lightSecondary = Color(0x991C1C1E)
    val sepiaPage = Color(0xFFF8F1E3)
    val sepiaInk = Color(0xFF4F321C)
    val sepiaSecondary = Color(0x994F321C)
    val darkPage = Color(0xFF121214)
    val darkInk = Color(0xFFE3E3E6)
    val darkSecondary = Color(0x99E3E3E6)
}

@Immutable
data class BadgeTone(val container: Color, val content: Color)

object BadgePalette {
    val sky = BadgeTone(Color(0xFF72D2FF), Color(0xFF003547))
    val blue = BadgeTone(Color(0xFFA8C7FA), Color(0xFF062E6F))
    val green = BadgeTone(Color(0xFF9DD89C), Color(0xFF0B3915))
    val amber = BadgeTone(Color(0xFFFFCA57), Color(0xFF422C00))
    val peach = BadgeTone(Color(0xFFFFBE88), Color(0xFF4D2600))
    val pink = BadgeTone(Color(0xFFFFAEDB), Color(0xFF5C113D))
    val teal = BadgeTone(Color(0xFF88D9E2), Color(0xFF00363D))
    val purple = BadgeTone(Color(0xFFD5B8FF), Color(0xFF381E72))

    val all: List<Pair<String, BadgeTone>> = listOf(
        "sky" to sky,
        "blue" to blue,
        "green" to green,
        "amber" to amber,
        "peach" to peach,
        "pink" to pink,
        "teal" to teal,
        "purple" to purple,
    )
}

object IllustrationPalette {
    val phoneBody = Color(0xFF141414)
    val phoneScreen = Color(0xFF383838)
    val trafficLights = listOf(Color(0xFFFF5F57), Color(0xFFFEBC2E), Color(0xFF28C840))
    val tabSwatches = listOf(Color(0xFF4691C3), Color(0xFFD37B8B), Color(0xFFD87249), Color(0xFF3EB489), Color(0xFF7873AF))
}

object WidgetPalette {
    val inkOnLight = Color(0xE60E0F10)
    val secondaryLabel = adaptive(Color(0x993C3C43), Color(0x99EBEBF5))
    val accent = adaptive(Color(0xFF007AFF), Color(0xFF0A84FF))
    val monogramFill = adaptive(Color(0x14787880), Color(0x29787880))
}

object IncognitoPalette {
    val startStops = listOf(Color(0xFF232327), Color(0xFF141416), Color(0xFF202024))
}
