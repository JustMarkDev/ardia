package com.ardia.android.browse

import com.ardia.browser.NightShadeMode
import com.ardia.browser.PageDownload
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NightShadeControllerTest {
    private class FakeSites(var global: NightShadeMode = NightShadeMode.Disabled) : AdaptiveDarkSites {
        val stored = HashMap<String, Boolean>()
        val toggled = ArrayList<String>()

        override fun globalMode() = global

        override fun choice(url: String): SiteDarkChoice = when (stored[site(url)]) {
            true -> SiteDarkChoice.On
            false -> SiteDarkChoice.Off
            null -> SiteDarkChoice.Default
        }

        override fun toggle(url: String): Boolean {
            toggled.add(url)
            val site = site(url)
            val everywhere = global != NightShadeMode.Disabled
            val on = !(stored[site] ?: everywhere)
            if (on == everywhere) stored.remove(site) else stored[site] = on
            return on
        }

        override fun reset(site: String): Boolean = stored.remove(site) != null

        private fun site(url: String) = url.removePrefix("https://").trimEnd('/')
    }

    @Test
    fun defaultSitesFollowTheGlobalModeAndOverridesWin() {
        val sites = FakeSites(NightShadeMode.Automatic)
        val shade = NightShadeController(sites)
        assertEquals(NightShadeMode.Automatic, shade.mode("example.com", isPrivate = false))
        sites.stored["example.com"] = true
        assertEquals(NightShadeMode.Always, shade.mode("Example.com", isPrivate = false))
        sites.stored["example.com"] = false
        assertEquals(NightShadeMode.Disabled, shade.mode("example.com", isPrivate = false))
        assertEquals(NightShadeMode.Disabled, shade.mode(null, isPrivate = false))
        assertEquals(NightShadeMode.Disabled, shade.mode("bad host/", isPrivate = false))
    }

    @Test
    fun isOnMatchesTheIphoneRules() {
        val sites = FakeSites(NightShadeMode.Automatic)
        val shade = NightShadeController(sites)
        assertTrue(shade.isOn("example.com", isPrivate = false, dark = true))
        assertFalse(shade.isOn("example.com", isPrivate = false, dark = false))
        sites.stored["example.com"] = true
        assertTrue(shade.isOn("example.com", isPrivate = false, dark = false))
    }

    @Test
    fun settingASiteTogglesTheStoreUntilItReachesTheWantedState() {
        val sites = FakeSites(NightShadeMode.Disabled)
        val shade = NightShadeController(sites)
        assertTrue(shade.setSite(true, "example.com", isPrivate = false))
        assertEquals(SiteDarkChoice.On, shade.choice("example.com", isPrivate = false))
        assertEquals(listOf("https://example.com/"), sites.toggled)
        assertTrue(shade.setSite(true, "example.com", isPrivate = false))
        assertEquals(1, sites.toggled.size)
        assertTrue(shade.setSite(false, "example.com", isPrivate = false))
        assertEquals(NightShadeMode.Disabled, shade.mode("example.com", isPrivate = false))
        val before = shade.revision.value
        assertFalse(shade.resetSite("example.com", isPrivate = false))
        assertEquals(before, shade.revision.value)
    }

    @Test
    fun turningOffASiteThatAdaptsEverywhereStoresAnOverride() {
        val sites = FakeSites(NightShadeMode.Always)
        val shade = NightShadeController(sites)
        assertTrue(shade.setSite(false, "news.example", isPrivate = false))
        assertEquals(SiteDarkChoice.Off, shade.choice("news.example", isPrivate = false))
        assertTrue(shade.resetSite("news.example", isPrivate = false))
        assertEquals(NightShadeMode.Always, shade.mode("news.example", isPrivate = false))
    }

    @Test
    fun endingTheSessionDropsOnlyPrivatePrompts() {
        val shade = NightShadeController(FakeSites())
        val queue = PendingDownloads()
        val privateFile = PageDownload("https://secret.example/a", "a", null, 1L, null, null, null, true)
        val publicFile = privateFile.copy(url = "https://public.example/b", isPrivate = false)
        queue.offer(privateFile)
        queue.offer(publicFile)
        queue.offer(privateFile.copy(url = "https://secret.example/c"))

        clearPrivateSessionState(queue, shade)

        assertEquals(1, queue.size)
        assertEquals(publicFile, queue.head.value)
    }

    @Test
    fun aNewPrivateSessionStartsWithoutOverridesEvenWithoutAnInterveningLookup() {
        val shade = NightShadeController(FakeSites())
        shade.setSite(true, "secret.example", isPrivate = true)
        assertEquals(SiteDarkChoice.On, shade.choice("secret.example", isPrivate = true))

        clearPrivateSessionState(PendingDownloads(), shade)

        assertEquals(SiteDarkChoice.Default, shade.choice("secret.example", isPrivate = true))
    }

    @Test
    fun privateTabsKeepOverridesInMemoryOnly() {
        val sites = FakeSites(NightShadeMode.Disabled)
        var privatesOpen = true
        val shade = NightShadeController(sites) { privatesOpen }
        assertTrue(shade.setSite(true, "secret.example", isPrivate = true))
        assertEquals(NightShadeMode.Always, shade.mode("secret.example", isPrivate = true))
        assertEquals(NightShadeMode.Disabled, shade.mode("secret.example", isPrivate = false))
        assertTrue(sites.stored.isEmpty())
        assertTrue(sites.toggled.isEmpty())
        privatesOpen = false
        assertEquals(NightShadeMode.Disabled, shade.mode("secret.example", isPrivate = true))
    }

    @Test
    fun privateTabsFallBackToTheStoredChoiceAndResetForgetsTheOverride() {
        val sites = FakeSites(NightShadeMode.Disabled)
        sites.stored["example.com"] = true
        val shade = NightShadeController(sites)
        assertEquals(NightShadeMode.Always, shade.mode("example.com", isPrivate = true))
        shade.setSite(false, "example.com", isPrivate = true)
        assertEquals(NightShadeMode.Disabled, shade.mode("example.com", isPrivate = true))
        assertTrue(shade.resetSite("example.com", isPrivate = true))
        assertEquals(NightShadeMode.Always, shade.mode("example.com", isPrivate = true))
        shade.setSite(false, "example.com", isPrivate = true)
        shade.privateBrowsingEnded()
        assertEquals(NightShadeMode.Always, shade.mode("example.com", isPrivate = true))
    }

    @Test
    fun applyCallsTheInstalledScriptLikeIphone() {
        assertEquals("window.__ardiaNightShade && window.__ardiaNightShade(\"always\")", NightShadeScript.apply(NightShadeMode.Always))
        assertEquals(NightShadeMode.Automatic, NightShadeScript.mode("automatic"))
        assertEquals(NightShadeMode.Disabled, NightShadeScript.mode("bogus"))
        assertEquals(NightShadeMode.Disabled, NightShadeScript.mode(null))
    }

    @Test
    fun theDarkeningCssMatchesTheIphoneAndEngineScripts() {
        val root = repoRoot()
        val sources = listOf(
            File(root, "apps/iphone/ArdiaRuntime/Sources/ArdiaRuntime/NightShade.swift"),
            File(root, "packages/phone/android/src/main/assets/ardia-browser/night-shade.js"),
        )
        sources.forEach { file ->
            assertEquals(file.path, NightShadeScript.CSS, cssIn(file.readText()))
        }
    }

    private fun cssIn(source: String): String {
        val start = source.indexOf("const CSS = ") + "const CSS = ".length
        val end = source.indexOf(";\n", start)
        return source.substring(start, end).replace(Regex("\"\\s*\\+\\s*\""), "").trim().removeSurrounding("\"").replace("\\\"", "\"")
    }

    private fun repoRoot(): File {
        var dir: File? = File(System.getProperty("user.dir")).absoluteFile
        while (dir != null) {
            if (File(dir, "apps/iphone").isDirectory && File(dir, "packages/phone").isDirectory) return dir
            dir = dir.parentFile
        }
        error("repository root not found")
    }
}
