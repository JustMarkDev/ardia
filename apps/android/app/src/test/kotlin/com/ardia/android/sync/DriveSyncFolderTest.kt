package com.ardia.android.sync

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DriveSyncFolderTest {
    private val chain = "a".repeat(26)
    private val scope = "b".repeat(26)
    private val file = "c".repeat(26)

    @Test
    fun rootAndTagPathsSplit() {
        assertEquals(emptyList<String>(), DriveSyncFolder.parts(""))
        assertEquals(listOf(chain), DriveSyncFolder.parts(chain))
        assertEquals(listOf(chain, scope, "$file.nns"), DriveSyncFolder.parts("$chain/$scope/$file.nns"))
    }

    @Test
    fun pathsOutsideTheLayoutAreRefused() {
        assertNull(DriveSyncFolder.parts("../$chain"))
        assertNull(DriveSyncFolder.parts("$chain/notatag"))
        assertNull(DriveSyncFolder.parts("$chain/$scope/$file.nns/extra"))
        assertNull(DriveSyncFolder.parts(".DS_Store"))
    }

    @Test
    fun onlySealedFilesAreFiles() {
        assertTrue(DriveSyncFolder.isFile(listOf(chain, scope, "$file.nns")))
        assertFalse(DriveSyncFolder.isFile(listOf(chain, scope, ".$file.nns.icloud")))
        assertFalse(DriveSyncFolder.isFile(listOf(chain, scope, "$file.txt")))
        assertFalse(DriveSyncFolder.isFile(listOf(chain, scope)))
    }

    @Test
    fun driveIdentityMatchesTheExpoApp() {
        assertEquals("drive:abc", SyncLocation.Drive("abc").identity)
        assertEquals("Google Drive", SyncLocation.Drive("abc").name)
    }
}
