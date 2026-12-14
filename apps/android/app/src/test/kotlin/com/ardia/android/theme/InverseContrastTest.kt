package com.ardia.android.theme

import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import com.ardia.design.LookRgb
import com.ardia.design.ProfileLook
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class InverseContrastTest {
    private fun Color.rgb() = LookRgb(red.toDouble(), green.toDouble(), blue.toDouble())

    private fun contrast(a: Color, b: Color) = a.rgb().contrast(b.rgb())

    private fun assertLegible(label: String, scheme: androidx.compose.material3.ColorScheme) {
        val fixed = scheme.withLegibleInverse()
        val action = contrast(fixed.inversePrimary, fixed.inverseSurface)
        val message = contrast(fixed.inverseOnSurface, fixed.inverseSurface)
        assertTrue("$label Undo contrast $action", action >= 4.5)
        assertTrue("$label message contrast $message", message >= 4.5)
    }

    @Test
    fun navyUndoOnANearBlackSnackbarIsLiftedToAA() {
        val broken = lightColorScheme(inversePrimary = Color(0xFF1F2A5C), inverseSurface = Color(0xFF1B1B1F), inverseOnSurface = Color(0xFFF2F0F4))
        assertTrue(contrast(broken.inversePrimary, broken.inverseSurface) < 4.5)
        assertLegible("light material you", broken)
    }

    @Test
    fun darkMaterialYouKeepsItsDarkActionLegibleOnALightSnackbar() {
        assertLegible("dark material you", darkColorScheme(inversePrimary = Color(0xFFB0C6FF), inverseSurface = Color(0xFFE3E2E6), inverseOnSurface = Color(0xFF303033)))
    }

    @Test
    fun classicSchemesMeetAAInBothAppearances() {
        listOf("#1F2A5C", "#FFE066", "#808080", "#D97757").forEach { accent ->
            val look = ProfileLook.forApp(null, syncEnabled = false)
            assertLegible("light classic $accent", classicScheme(accent, look, dark = false))
            assertLegible("dark classic $accent", classicScheme(accent, look, dark = true))
        }
    }

    @Test
    fun alreadyLegibleActionsAreLeftAlone() {
        val fine = lightColorScheme(inversePrimary = Color(0xFF9CD49F), inverseSurface = Color(0xFF2D322C))
        assertEquals(fine.inversePrimary, fine.withLegibleInverse().inversePrimary)
    }
}
