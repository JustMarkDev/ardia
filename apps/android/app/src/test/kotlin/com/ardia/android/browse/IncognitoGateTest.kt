package com.ardia.android.browse

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class IncognitoGateTest {
    private val main = File("src/main/kotlin/com/ardia/android")
    private val browser = main.resolve("browse/Browser.kt").readText()

    private fun body(signature: String): String = browser.substringAfter(signature, "").substringBefore("\n    }\n").also { assertTrue(signature, it.isNotEmpty()) }

    @Test
    fun anOldWebViewNeverShowsIncognitoWhateverTheOrder() {
        val steps = listOf(true, false)
        for (first in steps) for (second in steps) for (third in steps) {
            var refusals = 0
            val gate = IncognitoGate({ false }, { refusals++ })
            for (on in listOf(first, second, third)) {
                assertEquals(!on, gate.show(on))
                assertFalse(gate.shown.value)
            }
            assertEquals(listOf(first, second, third).count { it }, refusals)
        }
    }

    @Test
    fun aCurrentWebViewSwitchesIncognitoWithoutAMessage() {
        val gate = IncognitoGate({ true }, { throw AssertionError("refused") })
        for (on in listOf(true, true, false, true, false)) {
            assertTrue(gate.show(on))
            assertEquals(on, gate.shown.value)
        }
    }

    @Test
    fun onlyPrivateTabsAreRefused() {
        var refusals = 0
        val gate = IncognitoGate({ false }, { refusals++ })
        assertTrue(gate.admits(isPrivate = false))
        assertEquals(0, refusals)
        assertFalse(gate.admits(isPrivate = true))
        assertEquals(1, refusals)
    }

    @Test
    fun aPrivateTabIsRefusedBeforeItExists() {
        val opens = body("    fun openTab(").substringAfter("): String? {")
        assertTrue(opens.trimStart().startsWith("if (!incognitoGate.admits(isPrivate)) return null"))
        val shows = body("    private fun showTabKeepingLine(id: String) {")
        assertTrue(shows.indexOf("incognitoGate.show(tab.isPrivate)") in 0 until shows.indexOf("livePage(tab)"))
        val warms = body("    fun warmTab(id: String) {")
        assertTrue(warms.indexOf("separatesPrivatePages") in 0 until warms.indexOf("engine.open("))
    }

    @Test
    fun aRefusalNeverContinuesInARegularTab() {
        val switches = Regex("""(if \()?\w*\.?setIncognito\((?!false\))[^)]*\)+""")
        val callers = listOf("MainActivity.kt", "ui/AppRoot.kt").map { main.resolve(it).readText() }
        for (call in callers.flatMap { switches.findAll(it).map(MatchResult::value).toList() }) {
            assertTrue("$call ignores a refusal", call.startsWith("if ("))
        }
        assertTrue("if (setIncognito(true)) newTab()" in body("    fun newIncognitoTab() {"))
    }
}
