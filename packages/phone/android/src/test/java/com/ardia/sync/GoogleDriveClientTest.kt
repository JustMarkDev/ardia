package com.ardia.sync

import com.ardia.sync.core.SyncStorageUnavailable
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class GoogleDriveClientTest {
    @Test fun uploadsMetadataAndMediaInTheSameRequestAndReusesTheIdOnRetry() = driveServer { fake ->
        fake.answer(200, """{"ids":["object1"]}""")
        fake.answer(503, "")
        fake.answer(409, "")
        fake.answer(200, """{"id":"object1","name":"ardia-sync-v1.root.aaaaaaaaaaaaaaaaaaaaaaaaaa.chain","size":"3","mimeType":"application/octet-stream","md5Checksum":"900150983cd24fb0d6963f7d28e17f72"}""")
        fake.client().create("ardia-sync-v1.root.aaaaaaaaaaaaaaaaaaaaaaaaaa.chain", "abc".toByteArray())
        assertEquals(listOf("GET", "POST", "POST", "GET"), fake.methods)
        assertArrayEquals(fake.uploads[1], fake.uploads[2])
        assertEquals(true, fake.uploads[1].decodeToString().contains("abc"))
        assertEquals(true, fake.uploads[1].decodeToString().contains("appDataFolder"))
    }

    @Test fun aFailedUploadIsUnavailableAndDoesNotPublishMetadataOnItsOwn() = driveServer { fake ->
        fake.answer(200, """{"ids":["object2"]}""")
        fake.answer(503, "")
        fake.answer(503, "")
        fake.answer(404, "")
        assertThrows(SyncStorageUnavailable::class.java) {
            fake.client().create("ardia-sync-v1.root.aaaaaaaaaaaaaaaaaaaaaaaaaa.chain", byteArrayOf())
        }
        assertEquals(listOf("GET", "POST", "POST", "GET"), fake.methods)
    }

    @Test fun blocksAnExpiredFirstUploadAndChecksForPublicationBeforeFailingAnExpiredRetry() {
        val name = "ardia-sync-v1.root.aaaaaaaaaaaaaaaaaaaaaaaaaa.chain"
        for ((allowFirstAttempt, retryAfter) in listOf(false to null, true to null, true to "0")) driveServer { fake ->
            fake.answer(200, """{"ids":["object1"]}""")
            if (allowFirstAttempt) {
                fake.answer(503, "", retryAfter)
                fake.answer(404, "")
            }
            val allowedRequests = if (allowFirstAttempt) 2 else 1
            val uploadDeadline = IllegalStateException("expired")
            val create = {
                fake.client().create(name, "abc".toByteArray()) {
                    if (fake.methods.size >= allowedRequests) throw uploadDeadline
                }
            }
            if (allowFirstAttempt) assertThrows(SyncStorageUnavailable::class.java) { create() }
            else assertEquals(uploadDeadline, assertThrows(IllegalStateException::class.java) { create() })
            assertEquals(if (allowFirstAttempt) listOf("GET", "POST", "GET") else listOf("GET"), fake.methods)
        }
    }

    @Test fun throttlingWaitsBetweenCyclesAndHardPermissionIsDistinct() = driveServer { fake ->
        fake.answer(403, """{"error":{"errors":[{"reason":"userRateLimitExceeded"}]}}""", "2")
        fake.answer(429, "", "3")
        fake.answer(403, """{"error":{"errors":[{"reason":"storageQuotaExceeded"}]}}""")
        fake.answer(403, """{"error":{"errors":[{"reason":"insufficientPermissions"}]}}""")
        var now = 0L
        val refused = mutableListOf<Int>()
        val drive = fake.client(clock = { now }, refused = refused::add)
        assertThrows(SyncStorageUnavailable::class.java, drive::accountId)
        now = 1000
        assertThrows(SyncStorageUnavailable::class.java, drive::accountId)
        assertEquals(1, fake.paths.size)
        now = 2000
        assertThrows(SyncStorageUnavailable::class.java, drive::accountId)
        now = 4999
        assertThrows(SyncStorageUnavailable::class.java, drive::accountId)
        assertEquals(2, fake.paths.size)
        now = 5000
        assertThrows(SyncStorageUnavailable::class.java, drive::accountId)
        assertEquals(emptyList<Int>(), refused)
        assertThrows(DriveAccessRequired::class.java, drive::accountId)
        assertEquals(listOf(403), refused)
    }
}
