package com.ardia.sync

import com.ardia.sync.core.SyncKeys
import com.ardia.sync.core.SyncStorageUnavailable
import com.ardia.sync.core.SyncVault
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class GoogleDriveSyncStorageTest {
    @get:Rule val temp = TemporaryFolder()

    @Test fun triesTheNextCopyWhenTheFirstIsTruncatedOrDoesNotAuthenticate() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val id = SyncKeys.newFileId()
        val scope = keys.scopeTag("app")
        val name = "ardia-sync-v1.${keys.chainTag}.$scope.$id.nns"
        val payload = "{}".toByteArray()
        val good = keys.seal(payload, scope, id)
        val bad = good.copyOf().apply { this[lastIndex] = (last() + 1).toByte() }
        fake.answer(200, listOfFiles(entry("c", name, good.size), entry("a", name, good.size), entry("b", name, bad.size)))
        fake.answer(200, byteArrayOf(1))
        fake.answer(200, bad)
        fake.answer(200, good)
        val listing = SyncVault(GoogleDriveSyncStorage(fake.client()), keys).read("app", emptySet())
        assertEquals(listOf(id), listing.present)
        assertArrayEquals(payload, listing.files.single().payload)
        assertEquals(listOf("/drive/v3/files", "/drive/v3/files/a", "/drive/v3/files/b", "/drive/v3/files/c"), fake.paths)
    }

    @Test fun incompleteListsAndOfflineMediaNeverReturnAnEmptyOrDamagedReplica() = driveServer { fake ->
        fake.answer(200, """{"files":[],"nextPageToken":"p2"}""")
        fake.answer(200, """{"files":[],"incompleteSearch":true}""")
        val drive = fake.client()
        assertThrows(SyncStorageUnavailable::class.java) { drive.list("ardia-sync-v1.", true) }
        val keys = SyncKeys(ByteArray(32))
        val id = SyncKeys.newFileId()
        val name = "ardia-sync-v1.${keys.chainTag}.${keys.scopeTag("app")}.$id.nns"
        fake.answer(200, listOfFiles(entry("a", name, 1024)))
        fake.answer(503, "")
        val storage = GoogleDriveSyncStorage(drive)
        assertThrows(SyncStorageUnavailable::class.java) { SyncVault(storage, keys).read("app", emptySet()) }
        assertEquals(true, storage.timedOut)
    }

    @Test fun aRecoveryListingTimeoutLeavesTimeForTheWriteAndNormalPull() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val scope = keys.scopeTag("app")
        val file = SyncKeys.newFileId()
        val prefix = "ardia-sync-v1.${keys.chainTag}.$scope."
        val payload = "{}".toByteArray()
        val sealed = keys.seal(payload, scope, file)
        val rows = listOfFiles(entry("marker", "${prefix}scope", 0), entry("existing", "$prefix$file.nns", sealed.size))
        fake.answer(200, chainListing(keys))
        fake.answer(200, """{"files":[],"nextPageToken":"next"}""")
        fake.answer(200, rows)
        fake.answer(200, """{"ids":["upload"]}""")
        fake.answer(200, """{"id":"upload"}""")
        fake.answer(200, rows)
        fake.answer(200, sealed)

        var elapsed = 0L
        var recoveryRequests = 0
        val drive = fake.client(nanoTime = { elapsed }, cachedToken = {
            if (++recoveryRequests == 2) elapsed += TimeUnit.SECONDS.toNanos(1)
            "test-token"
        })
        val storage = GoogleDriveSyncStorage(drive)
        val host = SyncHost("phone", SyncFiles(temp.root), keys, storage)
        host.beginCycle()
        assertEquals("ok", host.chainStatus())
        elapsed = TimeUnit.SECONDS.toNanos(9)

        assertEquals("""{"error":"TimeoutError"}""", host.read("app", emptyList(), recovering = true))
        assertFalse(storage.timedOut)
        host.vault.write("app", payload)
        val pull = JSONObject(host.read("app", emptyList(), recovering = false))
        assertEquals(file, pull.getJSONArray("present").getString(0))
        assertEquals(0, pull.getJSONArray("pending").length())
        assertEquals(payload.decodeToString(), pull.getJSONArray("files").getJSONObject(0).getString("payload"))
        assertFalse(host.timedOut)
    }

    @Test fun aServiceErrorInOneRemovedSpaceLeavesTheNextRecoveryListingUsable() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val scope = "p:removed-second"
        val tag = keys.scopeTag(scope)
        val id = SyncKeys.newFileId()
        val payload = "{}".toByteArray()
        val sealed = keys.seal(payload, tag, id)
        fake.answer(503, "")
        fake.answer(200, listOfFiles(entry("existing", "ardia-sync-v1.${keys.chainTag}.$tag.$id.nns", sealed.size)))
        fake.answer(200, sealed)
        val storage = GoogleDriveSyncStorage(fake.client())
        val host = SyncHost("phone", SyncFiles(temp.root), keys, storage)
        host.beginCycle()

        assertThrows(SyncStorageUnavailable::class.java) { host.read("p:removed-first", emptyList(), recovering = true) }
        val listing = JSONObject(host.read(scope, emptyList(), recovering = true))
        assertEquals(id, listing.getJSONArray("files").getJSONObject(0).getString("id"))
        assertFalse(storage.timedOut)
        assertFalse(host.timedOut)
    }

    @Test fun malformedRecoveryPayloadsLeaveAllTwentyFourNormalDownloadsAvailable() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val ids = List(24) { SyncKeys.newFileId() }.sorted()
        val malformed = "{"
        val payload = "{}"
        fun answerScope(scope: String, text: String, downloads: Int) {
            val tag = keys.scopeTag(scope)
            val files = ids.map { keys.seal(text.toByteArray(), tag, it) }
            val rows = ids.zip(files).mapIndexed { index, (id, sealed) ->
                entry("file$index", "ardia-sync-v1.${keys.chainTag}.$tag.$id.nns", sealed.size)
            }
            fake.answer(200, listOfFiles(*rows.toTypedArray()))
            files.take(downloads).forEach { fake.answer(200, it) }
        }
        answerScope("p:removed", malformed, 8)
        answerScope("p:live", payload, 24)
        val host = SyncHost("phone", SyncFiles(temp.root), keys, GoogleDriveSyncStorage(fake.client(nanoTime = { 0L })))
        host.beginCycle()

        val recovery = JSONObject(host.read("p:removed", emptyList(), recovering = true))
        val inspected = recovery.getJSONArray("files")
        assertEquals(8, inspected.length())
        assertEquals(16, recovery.getJSONArray("pending").length())
        for (index in 0 until inspected.length()) {
            assertThrows(org.json.JSONException::class.java) { JSONObject(inspected.getJSONObject(index).getString("payload")) }
        }
        val pull = JSONObject(host.read("p:live", emptyList(), recovering = false))
        assertEquals(24, pull.getJSONArray("files").length())
        assertEquals(0, pull.getJSONArray("pending").length())
    }

    @Test fun recoveryLookupsShareOneTimeBudgetUntilTheNextCycle() = driveServer { fake ->
        repeat(2) { fake.answer(200, listOfFiles()) }
        var elapsed = 0L
        var recoveryRequests = 0
        val drive = fake.client(nanoTime = { elapsed }, cachedToken = {
            elapsed += TimeUnit.SECONDS.toNanos(if (++recoveryRequests == 2) 1 else 3)
            "test-token"
        })
        val host = SyncHost("phone", SyncFiles(temp.root), SyncKeys(ByteArray(32)), GoogleDriveSyncStorage(drive))
        val timeout = """{"error":"TimeoutError"}"""
        host.beginCycle()

        assertEquals(0, JSONObject(host.read("p:one", emptyList(), recovering = true)).getJSONArray("present").length())
        assertEquals(timeout, host.read("p:two", emptyList(), recovering = true))
        assertEquals(timeout, host.read("p:one", emptyList(), recovering = true))
        assertEquals(2, recoveryRequests)
        assertEquals(1, fake.paths.size)

        host.beginCycle()
        assertEquals(0, JSONObject(host.read("p:two", emptyList(), recovering = true)).getJSONArray("present").length())
    }

    @Test fun missingCachedCredentialsDeferRecoveryUntilNormalSyncRefreshesThem() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val tag = keys.scopeTag("app")
        val id = SyncKeys.newFileId()
        val prefix = "ardia-sync-v1.${keys.chainTag}.$tag."
        val payload = "{}".toByteArray()
        val sealed = keys.seal(payload, tag, id)
        val marker = entry("marker", "${prefix}scope", 0)
        fake.answer(200, chainListing(keys))
        fake.answer(200, listOfFiles(marker))
        fake.answer(200, """{"ids":["upload"]}""")
        fake.answer(200, """{"id":"upload"}""")
        fake.answer(200, listOfFiles(marker, entry("existing", "$prefix$id.nns", sealed.size)))
        fake.answer(200, sealed)

        var elapsed = 0L
        var refreshes = 0
        var cached: String? = null
        val drive = fake.client(nanoTime = { elapsed }, cachedToken = { cached }, token = {
            cached ?: "test-token".also {
                refreshes++
                elapsed += TimeUnit.SECONDS.toNanos(8)
                cached = it
            }
        })
        val host = SyncHost("phone", SyncFiles(temp.root), keys, GoogleDriveSyncStorage(drive))
        host.beginCycle()

        assertEquals("""{"error":"TimeoutError"}""", host.read("p:removed", emptyList(), recovering = true))
        assertEquals(0L, elapsed)
        assertEquals(0, refreshes)
        assertEquals(emptyList<String>(), fake.paths)

        host.vault.write("app", payload)
        val pull = JSONObject(host.read("app", emptyList(), recovering = false))
        assertEquals(id, pull.getJSONArray("files").getJSONObject(0).getString("id"))
        assertEquals(1, refreshes)
        assertFalse(host.timedOut)
    }

    @Test fun aBoundedReadReportsPendingFilesAndTheNextCycleMakesProgress() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val scope = keys.scopeTag("app")
        val first = "a".repeat(26)
        val second = "b".repeat(26)
        val prefix = "ardia-sync-v1.${keys.chainTag}.$scope."
        val payload = "{}".toByteArray()
        val one = keys.seal(payload, scope, first)
        val two = keys.seal(payload, scope, second)
        val rows = listOfFiles(entry("1", "$prefix$first.nns", one.size), entry("2", "$prefix$second.nns", two.size))
        fake.answer(200, rows)
        fake.answer(200, one)
        fake.answer(200, rows)
        fake.answer(200, two)
        val storage = GoogleDriveSyncStorage(fake.client(), readsPerCycle = 1)
        val vault = SyncVault(storage, keys)
        val initial = vault.read("app", emptySet())
        assertEquals(listOf(first), initial.files.map { it.id })
        assertEquals(listOf(second), initial.pending)
        assertEquals(listOf(first, second), initial.present)
        storage.resume()
        val rest = vault.read("app", setOf(first))
        assertEquals(listOf(second), rest.files.map { it.id })
        assertEquals(emptyList<String>(), rest.pending)
    }

    @Test fun missingDriveMarkersStayUnavailableUntilTheMarkerReturnsOrDeletionIsExplicit() = driveServer { fake ->
        val tag = "a".repeat(26)
        val chain = "ardia-sync-v1.root.$tag.chain"
        val deleted = "ardia-sync-v1.root.$tag.deleted"
        val live = listOfFiles(entry("chain", chain, 0))
        fake.answer(200, live)
        fake.answer(200, listOfFiles())
        fake.answer(200, listOfFiles())
        fake.answer(200, live)
        fake.answer(200, listOfFiles(entry("chain", chain, 0), entry("deleted", deleted, 0)))
        var now = 1_000L
        val storage = GoogleDriveSyncStorage(fake.client(clock = { now }), now = { now })
        for (expected in listOf("ok", "unavailable", "unavailable", "ok", "missing")) {
            storage.resume()
            assertEquals(expected, storage.chainStatus(tag))
            now += 61_000L
        }
    }

    @Test fun aStalledProfileGetsTheNextReadAndDamagedCopiesBackOff() = driveServer { fake ->
        val keys = SyncKeys(ByteArray(32))
        val app = keys.scopeTag("app")
        val profile = keys.scopeTag("p:profile")
        val first = "a".repeat(26)
        val second = "b".repeat(26)
        val payload = "{}".toByteArray()
        val bad = keys.seal(payload, app, first).apply { this[lastIndex] = (last() + 1).toByte() }
        val good = keys.seal(payload, profile, second)
        val appRow = entry("bad", "ardia-sync-v1.${keys.chainTag}.$app.$first.nns", bad.size)
        val nextRow = entry("next", "ardia-sync-v1.${keys.chainTag}.$app.$second.nns", bad.size)
        val profileRows = listOfFiles(entry("profile", "ardia-sync-v1.${keys.chainTag}.$profile.$second.nns", good.size))
        fake.answer(200, listOfFiles(appRow))
        fake.answer(200, bad)
        fake.answer(200, listOfFiles(appRow))
        fake.answer(200, profileRows)
        fake.answer(200, listOfFiles(appRow, nextRow))
        fake.answer(200, profileRows)
        fake.answer(200, good)
        val storage = GoogleDriveSyncStorage(fake.client(), readsPerCycle = 1)
        val vault = SyncVault(storage, keys)
        assertEquals(listOf(first), vault.read("app", emptySet()).damaged.map { it.id })
        assertEquals(listOf(second), vault.read("p:profile", emptySet()).pending)
        storage.resume()
        val appAgain = vault.read("app", emptySet())
        assertEquals(listOf(first), appAgain.damaged.map { it.id })
        assertEquals(listOf(second), appAgain.pending)
        assertArrayEquals(payload, vault.read("p:profile", emptySet()).files.single().payload)
        assertEquals(1, fake.paths.count { it.endsWith("/bad") })
    }

    @Test fun understandsAgeAndIgnoresOffNamespaceEntries() = driveServer { fake ->
        val tag = "aaaaaaaaaaaaaaaaaaaaaaaaaa"
        val file = "ardia-sync-v1.$tag.$tag.$tag.nns"
        fake.answer(200, listOfFiles(entry("wrong", "$file.zip", 2), entry("right", file, 3)))
        val storage = GoogleDriveSyncStorage(fake.client(), now = { 2000L })
        assertEquals(listOf("$tag.nns"), storage.names(listOf(tag, tag)))
        assertEquals(1000L, storage.ageMillis(listOf(tag, tag, "$tag.nns")))
    }

    private fun chainListing(keys: SyncKeys) =
        listOfFiles(entry("chain", "ardia-sync-v1.root.${keys.chainTag}.chain", 0))

    private fun entry(id: String, name: String, size: Int) = JSONObject()
        .put("id", id).put("name", name).put("size", size.toString())
        .put("mimeType", "application/octet-stream").put("modifiedTime", "1970-01-01T00:00:01.000Z")

    private fun listOfFiles(vararg entry: JSONObject) = JSONObject().put("files", JSONArray(entry.toList())).toString()
}
