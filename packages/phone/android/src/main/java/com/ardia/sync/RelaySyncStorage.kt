package com.ardia.sync

import com.ardia.sync.core.SyncStorage
import com.ardia.sync.core.SyncStorageUnavailable
import java.io.IOException

internal class RelaySyncStorage(
    private val relay: RelaySyncClient,
) : SyncStorage, CoordinatedStorage {
    override val name = "Ardia Sync Relay"
    override var timedOut = false
        private set
    private val scopeCache = mutableMapOf<String, Map<String, ByteArray>>()
    private var chainOk = false

    override fun resume() {
        relay.resume()
        scopeCache.clear()
        timedOut = false
    }

    override fun cancelAll() = relay.cancel()

    override fun names(path: List<String>): List<String>? = when (path.size) {
        0 -> try {
            relay.hello()
            chainOk = true
            listOf(relay.chainTag)
        } catch (_: RelayChainMissing) {
            chainOk = false
            emptyList()
        }
        1 -> if (path[0] == relay.chainTag) {
            val hello = relay.hello()
            val scopes = hello.optJSONObject("scopes")
            val out = ArrayList<String>()
            if (scopes != null) {
                val keys = scopes.keys()
                while (keys.hasNext()) out.add(keys.next())
            }
            out.sorted()
        } else {
            null
        }
        2 -> if (path[0] != relay.chainTag) {
            null
        } else {
            val scopeTag = path[1]
            val batch = relay.pull(scopeTag)
            val map = LinkedHashMap<String, ByteArray>()
            for (item in batch.items) {
                map["${item.fileId}.nns"] = item.bytes
            }
            scopeCache[scopeTag] = map
            batch.present.map { "$it.nns" }.distinct().sorted()
        }
        else -> null
    }

    override fun isDirectory(path: List<String>): Boolean = when (path.size) {
        0 -> true
        1 -> path[0] == relay.chainTag && (chainOk || try {
            relay.hello()
            chainOk = true
            true
        } catch (_: RelayChainMissing) {
            false
        })
        2 -> path[0] == relay.chainTag
        else -> false
    }

    override fun makeDirectory(path: List<String>) {
        if (path.isNotEmpty() && path[0] != relay.chainTag) {
            throw SyncStorageUnavailable("Relay chain tag mismatch.")
        }
    }

    override fun removeTree(path: List<String>) {
        scopeCache.clear()
    }

    override fun read(path: List<String>): ByteArray {
        if (path.size != 3 || path[0] != relay.chainTag) throw IOException("Invalid relay path.")
        val scopeTag = path[1]
        val fileName = path[2]
        scopeCache[scopeTag]?.get(fileName)?.let { return it }
        val fileId = fileName.removeSuffix(".nns")
        return relay.getBlob(scopeTag, fileId)
    }

    override fun write(path: List<String>, bytes: ByteArray) {
        if (path.size != 3 || path[0] != relay.chainTag) throw IOException("Invalid relay path.")
        val scopeTag = path[1]
        val fileId = path[2].removeSuffix(".nns")
        relay.push(scopeTag, fileId, bytes)
    }

    override fun remove(path: List<String>): Boolean {
        if (path.size != 3 || path[0] != relay.chainTag) return false
        val scopeTag = path[1]
        val fileId = path[2].removeSuffix(".nns")
        relay.removeFiles(scopeTag, listOf(fileId))
        return true
    }

    override fun ageMillis(path: List<String>): Long? = 0L
}
