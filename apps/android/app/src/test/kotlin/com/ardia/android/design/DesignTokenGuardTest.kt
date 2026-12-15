package com.ardia.android.design

import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.unit.Dp
import com.ardia.design.Corners
import com.ardia.design.NeutralScale
import com.ardia.design.Radius
import com.ardia.design.SemanticColors
import com.ardia.design.Spacing
import com.ardia.design.TextRole
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DesignTokenGuardTest {
    private val tokenDirectories = listOf("com/ardia/android/theme/")

    private val forbidden = mapOf(
        "raw color" to Regex("""\b(?:Color|ardiaColor)\(\s*0x"""),
        "hand-built corner shape" to Regex("""\b(?:RoundedCornerShape|CutCornerShape|AbsoluteRoundedCornerShape)\("""),
        "literal corner radius" to Regex("""\bCorners\.\w+\([^)\n]*?\b\d+(?:\.\d+)?\.dp"""),
    )

    private fun sourceRoot(): File {
        var dir: File? = File(System.getProperty("user.dir")).absoluteFile
        while (dir != null) {
            listOf("src/main/kotlin", "app/src/main/kotlin", "apps/android/app/src/main/kotlin")
                .map { File(dir, it) }
                .firstOrNull { File(it, "com/ardia/android").isDirectory }
                ?.let { return it }
            dir = dir.parentFile
        }
        error("apps/android/app/src/main/kotlin not found from ${System.getProperty("user.dir")}")
    }

    private fun sources(): List<Pair<String, String>> {
        val root = sourceRoot()
        return root.walkTopDown()
            .filter { it.isFile && it.extension == "kt" }
            .map { it.relativeTo(root).invariantSeparatorsPath to it.readText() }
            .sortedBy { it.first }
            .toList()
    }

    private fun isTokenFile(path: String): Boolean = tokenDirectories.any { path.startsWith(it) }

    private fun offenders(path: String, text: String): List<String> = forbidden.flatMap { (kind, pattern) ->
        pattern.findAll(text).map { match ->
            val line = text.substring(0, match.range.first).count { it == '\n' } + 1
            "$path:$line $kind `${match.value.trim()}`"
        }.toList()
    }

    @Test
    fun `app sources use design tokens for colors and corners outside theme token files`() {
        val files = sources()
        assertTrue("expected the app's Kotlin sources, found ${files.size}", files.size > 50)
        val found = files.filterNot { isTokenFile(it.first) }.flatMap { (path, text) -> offenders(path, text) }
        assertTrue("Use ardia-design or theme tokens instead:\n${found.joinToString("\n")}", found.isEmpty())
    }

    @Test
    fun `token files are the only allowed home for raw values`() {
        val tokenFiles = sources().filter { isTokenFile(it.first) }
        assertTrue(tokenFiles.isNotEmpty())
        assertTrue(tokenFiles.all { it.first.startsWith("com/ardia/android/theme/") })
    }

    @Test
    fun `the guard catches each forbidden pattern`() {
        val samples = listOf(
            "val ink = Color(0xFF112233)",
            "val ink = ardiaColor(0x112233)",
            "Modifier.clip(RoundedCornerShape(12.dp))",
            "shape = CutCornerShape(4.dp)",
            "Modifier.clip(Corners.of(14.dp))",
            "Modifier.clip(Corners.top(2.5.dp))",
        )
        samples.forEach { assertEquals(it, 1, offenders("sample.kt", it).size) }
        val allowed = listOf(
            "Modifier.clip(Corners.field)",
            "Modifier.clip(Corners.of(size / 5))",
            "Modifier.clip(Corners.top(Radius.panel))",
            "val ink = MaterialTheme.colorScheme.primary",
        )
        allowed.forEach { assertEquals(it, 0, offenders("sample.kt", it).size) }
    }

    @Test
    fun `radius has five increasing tiers`() {
        val values = Radius.tiers.map { it.second.value }
        assertEquals(listOf("control", "tile", "field", "card", "panel"), Radius.tiers.map { it.first })
        assertEquals(values.sorted(), values)
        assertEquals(values.size, values.toSet().size)
        assertEquals(Radius.tiers.size, Corners.tiers.size)
    }

    @Test
    fun `spacing scale increases`() {
        val values = Spacing.scale.map(Dp::value)
        assertEquals(values.sorted(), values)
        assertEquals(values.size, values.toSet().size)
    }

    @Test
    fun `semantic colors lead with twelve roles in both appearances`() {
        val light = SemanticColors.from(lightColorScheme(), dark = false)
        val dark = SemanticColors.from(darkColorScheme(), dark = true)
        assertEquals(12, light.roles.size)
        assertEquals(light.roles.map { it.first }, dark.roles.map { it.first })
        assertEquals(7, NeutralScale.steps.size)
        assertEquals(10, TextRole.entries.size)
    }
}
