package com.ardia.android.sync

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class LegacyExpoSyncTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val tree = "content://com.android.externalstorage.documents/tree/primary%3ADocuments"

    private fun expo(meta: String): File {
        val noBackup = folder.newFolder()
        File(noBackup, "Sync/sync.json").apply { parentFile.mkdirs() }.writeText(meta)
        File(noBackup, "Sync/sync-state.nns").writeText("state")
        return noBackup
    }

    @Test
    fun readsWhatTheExpoAppWrote() {
        val noBackup = expo(
            """{"deviceId":"dev-1","deviceName":"Pixel 9","folder":{"type":"tree","treeUri":"$tree","subfolder":"Ardia Sync","name":"Ardia Sync"},""" +
                """"enabled":true,"setupAt":1,"outOfSync":false,"retiringDeviceId":"dev-0","chainSeen":true,"skippedOversized":{}}""",
        )
        val read = LegacyExpoSync.read(noBackup) as LegacyExpoSync.Present
        assertEquals(
            ExpoSyncMeta("dev-1", "Pixel 9", ExpoSyncFolder.Tree(tree, "Ardia Sync", "Ardia Sync"), enabled = true, chainSeen = true, retiringDeviceId = "dev-0"),
            read.meta,
        )
        assertTrue(read.holdsSync)
        assertEquals(setOf(tree), read.folders)
        assertEquals(64, read.fingerprint.length)
    }

    @Test
    fun readsDriveAndPathFolders() {
        val drive = LegacyExpoSync.read(expo("""{"deviceId":"d","enabled":true,"folder":{"type":"drive","account":"1234","name":"Google Drive"}}""")) as LegacyExpoSync.Present
        assertEquals(ExpoSyncFolder.Drive("1234"), drive.meta?.folder)
        val path = LegacyExpoSync.read(expo("""{"deviceId":"d","enabled":true,"folder":{"type":"path","path":"/sdcard/x","name":"x"}}""")) as LegacyExpoSync.Present
        assertEquals(ExpoSyncFolder.Path, path.meta?.folder)
    }

    @Test
    fun unexpectedShapesAreUnreadable() {
        assertEquals(LegacyExpoSync.Unreadable, LegacyExpoSync.read(expo("""{"enabled":"yes"}""")))
        assertEquals(LegacyExpoSync.Unreadable, LegacyExpoSync.read(expo("""{"enabled":true,"outOfSync":1}""")))
        assertEquals(LegacyExpoSync.Unreadable, LegacyExpoSync.read(expo("""{"enabled":true,"folder":{"type":"cloud"}}""")))
        assertEquals(LegacyExpoSync.Unreadable, LegacyExpoSync.read(expo("""{"enabled":true,"folder":{"type":"drive"}}""")))
        assertEquals(LegacyExpoSync.Unreadable, LegacyExpoSync.read(expo("not json")))
    }

    @Test
    fun theFingerprintFollowsTheStateAndTheJournal() {
        val noBackup = expo("""{"deviceId":"d","enabled":true}""")
        val before = (LegacyExpoSync.read(noBackup) as LegacyExpoSync.Present).fingerprint
        assertEquals(before, (LegacyExpoSync.read(noBackup) as LegacyExpoSync.Present).fingerprint)
        File(noBackup, "Sync/sync-journal.nns").writeText("journal")
        val after = (LegacyExpoSync.read(noBackup) as LegacyExpoSync.Present).fingerprint
        assertNotEquals(before, after)
    }

    @Test
    fun theKeyBoxIsReadOnlyForAValidDeviceId() {
        val noBackup = expo("""{"deviceId":"d","enabled":true}""")
        File(noBackup, "Sync/Keys/sync-key-d").apply { parentFile.mkdirs() }.writeBytes(ByteArray(60))
        assertEquals(60, LegacyExpoSync.keyBox(noBackup, "d")?.size)
        assertEquals(null, LegacyExpoSync.keyBox(noBackup, "../d"))
    }

    @Test
    fun pendingInboxWorkPausesMigrationEvenWithoutPairingMetadata() {
        val root = folder.newFolder()
        val inbox = File(root, "PhoneSync/inbox.json")
        inbox.parentFile.mkdirs()
        inbox.writeText("""{"entries":[{"id":1,"removals":[{}]}]}""")
        assertEquals(LegacyExpoSync.PendingInbox, LegacyExpoSync.read(root))
        inbox.writeText("""[{"received":[{}]}]""")
        assertEquals(LegacyExpoSync.PendingInbox, LegacyExpoSync.read(root))
        inbox.writeText("""{"entries":[]}""")
        assertEquals(LegacyExpoSync.Absent, LegacyExpoSync.read(root))
        inbox.writeText("broken")
        assertEquals(LegacyExpoSync.Unreadable, LegacyExpoSync.read(root))
    }
}
