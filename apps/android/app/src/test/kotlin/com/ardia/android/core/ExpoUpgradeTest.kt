package com.ardia.android.core

import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreException
import com.ardia.mobile.ImportCounts
import com.ardia.mobile.LegacyImport
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.StorageCode
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ExpoUpgradeTest {
    @get:Rule
    val folder = TemporaryFolder()

    private class StoredPreferences(initial: Map<String, Any?>) : ExpoBlockingPreferences {
        val values = LinkedHashMap(initial)

        override fun values(): Map<String, Any?> = values.toMap()

        override fun hold(values: Map<String, String>): Boolean {
            this.values.putAll(values)
            return true
        }
    }

    private fun open(legacy: File? = null): Core = runBlocking {
        Core.open(
            CoreConfig(
                dataDir = File(folder.root, "core").absolutePath,
                appGroupDir = File(folder.root, "group").apply { mkdirs() }.absolutePath,
                legacyExpoDb = legacy?.absolutePath,
                workerThreads = 2u,
                checkIntegrity = true,
            ),
        )
    }

    private val counts = ImportCounts(tabs = 2u, archived = 1u, states = 2u, visits = 9u, settings = 3u, skipped = 0u)

    @Test
    fun blockingSettingsComeOverOnceAndNeverReplaceAChoiceMadeHere() {
        val core = open()
        val settings = core.settings()
        settings.set(SettingKey.BLOCKING_TRACKERS, SettingValue.Bool(true))
        val preferences = StoredPreferences(
            mapOf(
                "blocking.enabled" to false,
                "blocking.ads" to false,
                "blocking.trackers" to false,
                "blocking.exemptHosts" to "[\"example.com\",\"news.example\"]",
                "filters.selection" to "[\"easylist\"]",
                "filters.custom" to "[]",
            ),
        )
        val receipt = File(folder.root, "core/${ExpoBlockingCarry.RECEIPT}")
        val carried = ExpoBlockingCarry(settings, preferences, receipt).run()
        assertEquals(4, carried)
        assertEquals(SettingValue.Bool(false), settings.get(SettingKey.BLOCKING_ENABLED))
        assertEquals(SettingValue.Bool(false), settings.get(SettingKey.BLOCKING_ADS))
        assertEquals(SettingValue.Bool(true), settings.get(SettingKey.BLOCKING_TRACKERS))
        assertEquals(SettingValue.Text("[\"example.com\",\"news.example\"]"), settings.get(SettingKey.BLOCKING_EXEMPT_HOSTS))
        assertEquals(SettingValue.Text("[\"easylist\"]"), settings.get(SettingKey.FILTER_SELECTION))
        assertTrue(receipt.isFile)

        settings.set(SettingKey.BLOCKING_ENABLED, SettingValue.Bool(true))
        assertEquals(0, ExpoBlockingCarry(settings, preferences, receipt).run())
        assertEquals(SettingValue.Bool(true), settings.get(SettingKey.BLOCKING_ENABLED))
        runBlocking { core.shutdown() }
    }

    @Test
    fun aValueTheCoreRefusesIsHeldLocallyInsteadOfDropped() {
        val core = open()
        val refused = "[\"has a\u0007 bell\"]"
        val preferences = StoredPreferences(mapOf("blocking.exemptHosts" to refused))
        val carried = ExpoBlockingCarry(core.settings(), preferences, File(folder.root, "core/${ExpoBlockingCarry.RECEIPT}")).run()
        assertEquals(1, carried)
        assertEquals(refused, preferences.values[ExpoBlockingCarry.heldLocally("blocking.exemptHosts")])
        runBlocking { core.shutdown() }
    }

    @Test
    fun aFreshInstallWithNoExpoDataOpensEmptyAndSettles() = runBlocking {
        val expo = ExpoFiles(File(folder.root, "files"), File(folder.root, "no_backup"), folder.root)
        File(folder.root, "files").mkdirs()
        assertFalse(expo.olderAppPending())
        assertEquals(null, expo.importSource())
        val core = open(expo.importSource())
        val report = ExpoUpgrades.run(
            olderAppPending = false,
            importLegacy = { core.importLegacy() },
            carryBlocking = { ExpoBlockingCarry(core.settings(), StoredPreferences(emptyMap()), File(folder.root, "core/${ExpoBlockingCarry.RECEIPT}")).run() },
            carryPictures = { error("pictures are only carried after an import") },
        )
        assertEquals(ExpoUpgradeReport(ExpoDatabase.NoExpoData, 0, 0), report)
        assertTrue(core.tabs().snapshot().open.isEmpty())
        core.shutdown()
    }

    @Test
    fun anExpoFolderWithoutADatabaseImportsNothingAndLeavesNoMarker() = runBlocking {
        val expo = ExpoFiles(File(folder.root, "files"), File(folder.root, "no_backup"), folder.root)
        expo.databaseFolder.mkdirs()
        val source = checkNotNull(expo.importSource())
        val core = open(source)
        assertTrue(core.importLegacy() is LegacyImport.NothingToImport)
        assertFalse(File(folder.root, "core/LegacyExpo.imported").exists())
        core.shutdown()
    }

    @Test
    fun theOlderAppsUnfinishedImportHoldsTheExpoImportBack() = runBlocking {
        File(folder.root, "databases").mkdirs()
        File(folder.root, "databases/browser.db").writeText("older")
        val expo = ExpoFiles(File(folder.root, "files"), File(folder.root, "no_backup"), folder.root)
        assertTrue(expo.olderAppPending())
        var asked = false
        val report = ExpoUpgrades.run(
            olderAppPending = expo.olderAppPending(),
            importLegacy = { asked = true; LegacyImport.NothingToImport },
            carryBlocking = { error("blocking waits for the import") },
            carryPictures = { error("pictures wait for the import") },
        )
        assertFalse(asked)
        assertEquals(ExpoDatabase.OlderAppPending, report.database)
        assertTrue(report.expoDataLeftBehind)
    }

    @Test
    fun aFailedImportIsRetriedOnceThenRefusesToOpen() = runBlocking {
        var calls = 0
        val recovered = ExpoUpgrades.run(
            olderAppPending = false,
            importLegacy = {
                calls++
                if (calls == 1) throw CoreException.Storage(StorageCode.BUSY)
                LegacyImport.Imported(counts)
            },
            carryBlocking = { 0 },
            carryPictures = { 1 },
        )
        assertEquals(2, calls)
        assertEquals(ExpoUpgradeReport(ExpoDatabase.Imported(counts), 0, 1), recovered)

        calls = 0
        try {
            ExpoUpgrades.run(false, { calls++; throw CoreException.Storage(StorageCode.IO) }, { 0 }, { 0 })
            fail("a failed import must not open as a success")
        } catch (failed: ExpoUpgradeFailed) {
            assertFalse(failed.newer)
        }
        assertEquals(ExpoUpgrades.ATTEMPTS, calls)
    }

    @Test
    fun aNewerExpoDatabaseRefusesToOpenWithoutSettling() = runBlocking {
        var carried = false
        try {
            ExpoUpgrades.run(false, { LegacyImport.Newer }, { carried = true; 0 }, { 0 })
            fail("a newer database must not open as a success")
        } catch (failed: ExpoUpgradeFailed) {
            assertTrue(failed.newer)
        }
        assertFalse(carried)
    }

    @Test
    fun aFailedBlockingCarryRefusesToOpen() = runBlocking {
        try {
            ExpoUpgrades.run(false, { LegacyImport.AlreadyImported }, { throw CoreException.Storage(StorageCode.FULL) }, { 0 })
            fail("a failed carry must not open as a success")
        } catch (failed: ExpoUpgradeFailed) {
            assertFalse(failed.newer)
        }
    }

    @Test
    fun picturesOfImportedTabsAreCopiedOnceAndTheExpoCopiesStay() {
        val from = folder.newFolder("PageSnapshots")
        val into = File(folder.root, "pictures")
        File(from, "a.jpg").writeBytes(byteArrayOf(1, 2, 3))
        File(from, "b.jpg").writeBytes(byteArrayOf(4))
        File(from, "unreferenced.jpg").writeBytes(byteArrayOf(5))
        into.mkdirs()
        File(into, "b.jpg").writeBytes(byteArrayOf(9))
        val receipt = File(folder.root, "core/${ExpoPictureCarry.RECEIPT}")
        val carry = ExpoPictureCarry(from, into, receipt)
        assertEquals(1, carry.run(listOf("a.jpg", "b.jpg", "missing.jpg", "../escape.jpg", ".hidden")))
        assertArrayEquals(byteArrayOf(1, 2, 3), File(into, "a.jpg").readBytes())
        assertArrayEquals(byteArrayOf(9), File(into, "b.jpg").readBytes())
        assertFalse(File(into, "unreferenced.jpg").exists())
        assertTrue(File(from, "a.jpg").isFile)
        assertTrue(receipt.isFile)
        File(into, "a.jpg").delete()
        assertEquals(0, carry.run(listOf("a.jpg")))
        File(from, "later.jpg").writeBytes(byteArrayOf(6))
        assertEquals(1, carry.run(listOf("a.jpg", "later.jpg")))
        assertArrayEquals(byteArrayOf(6), File(into, "later.jpg").readBytes())
        assertFalse(File(into, "a.jpg").exists())
    }
}
