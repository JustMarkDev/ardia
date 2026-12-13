package com.ardia.android.sync

import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ExpoSyncMigrationTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val deviceId = "expo-device-1"
    private val oldId = "expo-device-0"
    private val tree = "content://com.android.externalstorage.documents/tree/primary%3ADocuments"
    private val box = ByteArray(60) { it.toByte() }
    private val state = "sealed state".toByteArray()
    private val journal = "sealed journal".toByteArray()

    private val noBackup by lazy { folder.newFolder("no_backup") }
    private val native by lazy { File(noBackup, "sync") }
    private val stateDir by lazy { File(native, "state") }
    private val expoDir by lazy { File(noBackup, "Sync") }

    private class Records : ExpoSyncRecords {
        var pairing: SyncPairing? = null
        var stopping: SyncPairing? = null
        val ghosts = ArrayList<String>()
        var failSaves = false

        override fun hasPairing() = pairing != null
        override fun savePairing(pairing: SyncPairing): Boolean {
            if (failSaves) return false
            this.pairing = pairing
            return true
        }
        override fun stoppingDeviceId() = stopping?.deviceId
        override fun recordStopping(pairing: SyncPairing): Boolean {
            if (failSaves) return false
            stopping = pairing
            return true
        }
        override fun ghost(deviceIds: List<String>): Boolean {
            if (failSaves) return false
            ghosts += deviceIds
            return true
        }
    }

    private class Keys(var answer: ExpoKeyAdoption = ExpoKeyAdoption.ADOPTED) : ExpoKeyAdopter {
        val asked = ArrayList<Pair<String, ByteArray>>()
        override fun adopt(deviceId: String, box: ByteArray): ExpoKeyAdoption {
            asked += deviceId to box
            return answer
        }
    }

    private val records = Records()
    private val keys = Keys()
    private val migration by lazy { ExpoSyncMigration(noBackup, native, stateDir, keys, records) { it.contains("@") || it.all(Char::isDigit) } }

    private fun meta(
        enabled: Boolean = true,
        id: String? = deviceId,
        retiring: String? = null,
        folder: ExpoSyncFolder? = ExpoSyncFolder.Tree(tree, "Ardia Sync", "Documents"),
        outOfSync: Boolean = false,
    ) = ExpoSyncMeta(
        deviceId = id,
        deviceName = "Pixel 9",
        folder = folder,
        enabled = enabled,
        outOfSync = outOfSync,
        chainSeen = true,
        retiringDeviceId = retiring,
    )

    private fun legacy(meta: ExpoSyncMeta = meta(), fingerprint: String = "f1") =
        LegacyExpoSync.Present(setOfNotNull(meta.treeUri), holdsSync = true, meta = meta, fingerprint = fingerprint)

    private fun writeExpo(keyFor: String? = deviceId) {
        File(expoDir, "sync.json").apply { parentFile.mkdirs() }.writeText("{}")
        File(expoDir, LegacyExpoSync.STATE_FILE).writeBytes(state)
        File(expoDir, LegacyExpoSync.JOURNAL_FILE).writeBytes(journal)
        if (keyFor != null) File(expoDir, "Keys/sync-key-$keyFor").apply { parentFile.mkdirs() }.writeBytes(box)
    }

    private fun marker() = ExpoSyncMigration.Marker.load(File(native, ExpoSyncMigration.MARKER_FILE))

    @Test
    fun adoptsTheExpoIdentityStateAndKeyAndLeavesTheExpoFilesInPlace() {
        writeExpo()
        val outcome = migration.run(legacy(meta(retiring = oldId)), ExpoBrowsingImport.READY, "Android")
        val pairing = (outcome as ExpoSyncOutcome.Migrated).pairing
        assertEquals(deviceId, pairing.deviceId)
        assertEquals("Pixel 9", pairing.deviceName)
        assertEquals(tree, pairing.treeUri)
        assertEquals("Ardia Sync", pairing.subfolder)
        assertEquals("[\"$tree\",\"Ardia Sync\"]", pairing.folderIdentity)
        assertTrue(pairing.chainSeen)
        assertEquals(listOf(oldId), pairing.ghosts)
        assertEquals(pairing, records.pairing)
        assertEquals(deviceId, keys.asked.single().first)
        assertArrayEquals(box, keys.asked.single().second)
        assertArrayEquals(state, File(stateDir, LegacyExpoSync.STATE_FILE).readBytes())
        assertArrayEquals(journal, File(stateDir, LegacyExpoSync.JOURNAL_FILE).readBytes())
        assertFalse(File(stateDir, LegacyExpoSync.FRESH_FILE).exists())
        assertArrayEquals(state, File(expoDir, LegacyExpoSync.STATE_FILE).readBytes())
        assertArrayEquals(box, File(expoDir, "Keys/sync-key-$deviceId").readBytes())
        assertEquals(ExpoSyncMigration.Phase.MIGRATED, marker()?.phase)
        assertNull(migration.refusal(legacy(meta(retiring = oldId))))
    }

    @Test
    fun aStoppedMigratedPairingIsNeverAdoptedAgainFromTheStaleExpoFiles() {
        writeExpo()
        assertTrue(migration.run(legacy(), ExpoBrowsingImport.READY, "Android") is ExpoSyncOutcome.Migrated)
        records.pairing = null
        File(stateDir, LegacyExpoSync.STATE_FILE).delete()
        File(stateDir, LegacyExpoSync.JOURNAL_FILE).delete()
        assertEquals(ExpoSyncOutcome.NothingToDo, migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        assertFalse(File(stateDir, LegacyExpoSync.STATE_FILE).exists())
        assertNull(records.pairing)
        assertEquals(1, keys.asked.size)
    }

    @Test
    fun syncWaitsForTheBrowsingImportSoItNeverPublishesAnEmptyPhone() {
        writeExpo()
        for ((browsing, problem) in listOf(
            ExpoBrowsingImport.PENDING to ExpoSyncMigration.IMPORT_PENDING_PROBLEM,
            ExpoBrowsingImport.FAILED to ExpoSyncMigration.IMPORT_FAILED_PROBLEM,
            ExpoBrowsingImport.MISSING to ExpoSyncMigration.IMPORT_MISSING_PROBLEM,
        )) {
            assertEquals(ExpoSyncOutcome.Held(problem), migration.run(legacy(), browsing, "Android"))
        }
        assertTrue(keys.asked.isEmpty())
        assertFalse(stateDir.exists())
        assertNull(marker())
        assertEquals(LegacyExpoSync.HELD_PROBLEM, migration.refusal(legacy()))
    }

    @Test
    fun differentNativeStateIsNeverOverwritten() {
        writeExpo()
        File(stateDir, LegacyExpoSync.STATE_FILE).apply { parentFile.mkdirs() }.writeText("native")
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.CONFLICT_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        assertEquals("native", File(stateDir, LegacyExpoSync.STATE_FILE).readText())
        assertNull(records.pairing)
        assertTrue(keys.asked.isEmpty())
    }

    @Test
    fun anExistingNativePairingOrPendingStopHoldsTheMigration() {
        writeExpo()
        records.stopping = SyncPairing("native-1", "Phone", tree, null, "Docs", "x")
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.CONFLICT_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        records.stopping = null
        records.pairing = SyncPairing("native-1", "Phone", tree, null, "Docs", "x")
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.CONFLICT_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        assertTrue(keys.asked.isEmpty())
    }

    @Test
    fun aMissingKeyRetiresTheOldIdentityAndLetsThePhonePairAgain() {
        writeExpo(keyFor = null)
        val outcome = migration.run(legacy(meta(retiring = oldId)), ExpoBrowsingImport.READY, "Android")
        assertEquals(ExpoSyncOutcome.Lost(ExpoSyncMigration.LOST_PROBLEM), outcome)
        assertEquals(listOf(deviceId, oldId), records.ghosts)
        assertNull(records.pairing)
        assertFalse(stateDir.exists())
        assertTrue(File(expoDir, LegacyExpoSync.STATE_FILE).exists())
        assertNull(migration.refusal(legacy(meta(retiring = oldId))))
        assertEquals(ExpoSyncOutcome.NothingToDo, migration.run(legacy(meta(retiring = oldId)), ExpoBrowsingImport.READY, "Android"))
    }

    @Test
    fun aKeyThatNoLongerOpensIsTreatedAsLost() {
        writeExpo()
        keys.answer = ExpoKeyAdoption.GONE
        assertTrue(migration.run(legacy(), ExpoBrowsingImport.READY, "Android") is ExpoSyncOutcome.Lost)
        assertFalse(stateDir.exists())
    }

    @Test
    fun unavailableSecureStorageHoldsAndTheNextLaunchFinishes() {
        writeExpo()
        keys.answer = ExpoKeyAdoption.UNAVAILABLE
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.KEY_UNAVAILABLE_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        assertNull(marker())
        keys.answer = ExpoKeyAdoption.ADOPTED
        assertTrue(migration.run(legacy(), ExpoBrowsingImport.READY, "Android") is ExpoSyncOutcome.Migrated)
    }

    @Test
    fun aDifferentNativeKeyForTheSameDeviceHolds() {
        writeExpo()
        keys.answer = ExpoKeyAdoption.CONFLICT
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.CONFLICT_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        assertFalse(stateDir.exists())
    }

    @Test
    fun anInterruptedMigrationResumesFromWhereItStopped() {
        writeExpo()
        records.failSaves = true
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.SAVE_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
        assertEquals(ExpoSyncMigration.Phase.ADOPTING, marker()?.phase)
        assertTrue(File(stateDir, LegacyExpoSync.STATE_FILE).exists())
        assertEquals(LegacyExpoSync.HELD_PROBLEM, migration.refusal(legacy()))
        records.failSaves = false
        assertTrue(migration.run(legacy(), ExpoBrowsingImport.READY, "Android") is ExpoSyncOutcome.Migrated)
        assertArrayEquals(journal, File(stateDir, LegacyExpoSync.JOURNAL_FILE).readBytes())
    }

    @Test
    fun anExpoAppThatOutOfSyncedRetiresItsIdentity() {
        writeExpo()
        assertTrue(migration.run(legacy(meta(outOfSync = true)), ExpoBrowsingImport.READY, "Android") is ExpoSyncOutcome.Lost)
        assertEquals(listOf(deviceId), records.ghosts)
        assertTrue(keys.asked.isEmpty())
    }

    @Test
    fun anUnfinishedExpoStopBecomesANativePendingStop() {
        writeExpo(keyFor = oldId)
        val outcome = migration.run(legacy(meta(enabled = false, id = null, retiring = oldId)), ExpoBrowsingImport.PENDING, "Android")
        val pending = (outcome as ExpoSyncOutcome.Retiring).pairing
        assertEquals(oldId, pending.deviceId)
        assertEquals(pending, records.stopping)
        assertNull(records.pairing)
        assertArrayEquals(state, File(stateDir, LegacyExpoSync.STATE_FILE).readBytes())
        assertEquals(ExpoSyncMigration.Phase.RETIRING, marker()?.phase)
        assertNull(migration.guard(pending, legacy(meta(enabled = false, id = null, retiring = oldId)), retiring = true))
        assertEquals(ExpoSyncMigration.CHANGED_PROBLEM, migration.guard(pending, legacy(fingerprint = "changed"), retiring = true))
    }

    @Test
    fun anExpoAppThatRanAgainAfterTheMoveIsNotTrusted() {
        writeExpo()
        val pairing = (migration.run(legacy(), ExpoBrowsingImport.READY, "Android") as ExpoSyncOutcome.Migrated).pairing
        assertNull(migration.guard(pairing, legacy()))
        assertEquals(ExpoSyncMigration.CHANGED_PROBLEM, migration.guard(pairing, LegacyExpoSync.Absent))
        assertEquals(ExpoSyncMigration.CHANGED_PROBLEM, migration.guard(pairing, legacy(meta(id = oldId), fingerprint = "changed")))
        assertEquals(LegacyExpoSync.UNREADABLE_PROBLEM, migration.guard(pairing, LegacyExpoSync.Unreadable))
        val changed = legacy(fingerprint = "f2")
        assertEquals(ExpoSyncMigration.CHANGED_PROBLEM, migration.guard(pairing, changed))
        records.pairing = null
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.CHANGED_PROBLEM), migration.run(changed, ExpoBrowsingImport.READY, "Android"))
        assertEquals(LegacyExpoSync.HELD_PROBLEM, migration.refusal(changed))
    }

    @Test
    fun theGuardRecordsAMigrationWhoseLastStepWasInterrupted() {
        val pairing = SyncPairing(deviceId, "Pixel 9", tree, "Ardia Sync", "Ardia Sync", "x")
        assertEquals(ExpoSyncMigration.CONFLICT_PROBLEM, migration.guard(pairing, legacy()))
        assertTrue(ExpoSyncMigration.Marker(ExpoSyncMigration.Phase.ADOPTING, legacy().fingerprint, deviceId).save(File(native, ExpoSyncMigration.MARKER_FILE)))
        assertNull(migration.guard(pairing, legacy()))
        assertEquals(ExpoSyncMigration.Phase.MIGRATED, marker()?.phase)
        assertNull(migration.guard(SyncPairing("someone-else", "P", tree, null, "D", "y"), legacy(fingerprint = "f9")))
    }

    @Test
    fun anUnreadableMarkerHoldsInsteadOfStartingOver() {
        writeExpo()
        File(native, ExpoSyncMigration.MARKER_FILE).apply { parentFile.mkdirs() }.writeText("garbage")
        assertEquals(ExpoSyncOutcome.Held(ExpoSyncMigration.CONFLICT_PROBLEM), migration.run(legacy(), ExpoBrowsingImport.READY, "Android"))
    }

    @Test
    fun aDisabledExpoAppWithNothingToRetireUnblocksPairing() {
        val disabled = legacy(meta(enabled = false, id = null))
        assertEquals(ExpoSyncOutcome.NothingToDo, migration.run(disabled, ExpoBrowsingImport.MISSING, "Android"))
        assertNull(migration.refusal(disabled))
        assertEquals(LegacyExpoSync.UNREADABLE_PROBLEM, migration.refusal(LegacyExpoSync.Unreadable))
        assertEquals(ExpoSyncOutcome.Held(LegacyExpoSync.UNREADABLE_PROBLEM), migration.run(LegacyExpoSync.Unreadable, ExpoBrowsingImport.READY, "Android"))
        assertEquals(ExpoSyncOutcome.NothingToDo, migration.run(LegacyExpoSync.Absent, ExpoBrowsingImport.READY, "Android"))
    }

    @Test
    fun plansCoverEveryExpoFolder() {
        val drive = { id: String -> id == "1234" }
        val onDrive = ExpoSyncMigration.plan(meta(folder = ExpoSyncFolder.Drive("1234")), "Android", drive) as ExpoSyncPlan.Adopt
        assertEquals("1234", onDrive.pairing.driveAccount)
        assertEquals("drive:1234", onDrive.pairing.folderIdentity)
        assertTrue(onDrive.pairing.chainSeen)
        assertEquals(ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM), ExpoSyncMigration.plan(meta(folder = ExpoSyncFolder.Drive("nope")), "Android", drive))
        assertEquals(ExpoSyncPlan.Lose(listOf(deviceId)), ExpoSyncMigration.plan(meta(folder = ExpoSyncFolder.Path), "Android", drive))
        assertEquals(ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM), ExpoSyncMigration.plan(meta(folder = null), "Android", drive))
        assertEquals(
            ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM),
            ExpoSyncMigration.plan(meta(folder = ExpoSyncFolder.Tree(tree, "Elsewhere", "x")), "Android", drive),
        )
        assertEquals(ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM), ExpoSyncMigration.plan(meta(id = "bad id"), "Android", drive))
        val atRoot = ExpoSyncMigration.plan(meta(folder = ExpoSyncFolder.Tree(tree, null, "Documents")), "Android", drive) as ExpoSyncPlan.Adopt
        assertEquals("[\"$tree\",null]", atRoot.pairing.folderIdentity)
        assertEquals("Documents", atRoot.pairing.folderName)
        val unnamed = ExpoSyncMigration.plan(meta().copy(deviceName = "  "), "Galaxy", drive) as ExpoSyncPlan.Adopt
        assertEquals("Galaxy", unnamed.pairing.deviceName)
    }

    @Test
    fun choosingTheSameFolderAgainKeepsTheExpoIdentity() {
        val pairing = SyncPairing(deviceId, "Pixel 9", tree, "Ardia Sync", "Ardia Sync", ExpoSyncMigration.expoTreeIdentity(tree, "Ardia Sync"))
        val same = pairing.at(SyncLocation.Folder(SyncFolderPlace(tree, "Ardia Sync", "Ardia Sync")))
        assertEquals(pairing.folderIdentity, same.folderIdentity)
        val moved = pairing.at(SyncLocation.Folder(SyncFolderPlace("$tree%2Fother", null, "other")))
        assertEquals(SyncPairing.identity("$tree%2Fother", null), moved.folderIdentity)
    }

    @Test
    fun copiesAreVerifiedAndAtomic() {
        val from = folder.newFile("from").apply { writeBytes(ByteArray(200_000) { (it % 251).toByte() }) }
        val to = File(folder.root, "deep/to")
        assertTrue(DurableFile.copy(from, to))
        assertArrayEquals(from.readBytes(), to.readBytes())
        assertFalse(DurableFile.copy(File(folder.root, "missing"), File(folder.root, "never")))
        assertFalse(File(folder.root, "never").exists())
        assertTrue(to.parentFile.listFiles()!!.none { it.name.endsWith(".partial") })
    }
}
