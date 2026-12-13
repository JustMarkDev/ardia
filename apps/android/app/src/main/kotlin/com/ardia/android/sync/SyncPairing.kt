package com.ardia.android.sync

import java.io.File
import java.security.MessageDigest
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

data class SyncPairing(
    val deviceId: String,
    val deviceName: String,
    val treeUri: String,
    val subfolder: String?,
    val folderName: String,
    val folderIdentity: String,
    val chainSeen: Boolean = false,
    val ghosts: List<String> = emptyList(),
    val driveAccount: String? = null,
) {
    val folder: SyncFolderPlace get() = SyncFolderPlace(treeUri, subfolder, folderName)

    val usesDrive: Boolean get() = driveAccount != null

    val location: SyncLocation get() = driveAccount?.let(SyncLocation::Drive) ?: SyncLocation.Folder(folder)

    fun at(location: SyncLocation): SyncPairing = when (location) {
        is SyncLocation.Folder -> copy(
            treeUri = location.place.treeUri,
            subfolder = location.place.subfolder,
            folderName = location.place.name,
            folderIdentity = folderIdentity.takeIf { sameFolderAs(location.place) && it.isNotEmpty() } ?: location.identity,
            driveAccount = null,
        )
        is SyncLocation.Drive -> copy(
            treeUri = "",
            subfolder = null,
            folderName = location.name,
            folderIdentity = location.identity,
            driveAccount = location.account,
        )
    }

    private fun sameFolderAs(place: SyncFolderPlace): Boolean =
        driveAccount == null && treeUri.isNotEmpty() && treeUri == place.treeUri && subfolder == place.subfolder

    fun toJson(): JSONObject = JSONObject()
        .put("version", VERSION)
        .put("deviceId", deviceId)
        .put("deviceName", deviceName)
        .put("treeUri", treeUri)
        .put("subfolder", subfolder ?: JSONObject.NULL)
        .put("folderName", folderName)
        .put("folderIdentity", folderIdentity)
        .put("chainSeen", chainSeen)
        .put("ghosts", JSONArray(ghosts))
        .put("driveAccount", driveAccount ?: JSONObject.NULL)

    companion object {
        const val VERSION = 1
        const val LARGEST = 64 * 1024
        const val MOST_GHOSTS = 16
        const val LONGEST_NAME = 64

        fun fromJson(json: JSONObject): SyncPairing? = try {
            if (json.getInt("version") != VERSION) {
                null
            } else {
                val deviceId = json.getString("deviceId")
                val treeUri = json.getString("treeUri")
                val driveAccount = json.optString("driveAccount").takeIf { !json.isNull("driveAccount") && it.isNotEmpty() }
                val placed = if (driveAccount != null) DriveAuthorization.isAccount(driveAccount) && treeUri.isEmpty() else treeUri.isNotEmpty()
                if (!isDeviceId(deviceId) || !placed) {
                    null
                } else {
                    SyncPairing(
                        deviceId = deviceId,
                        deviceName = cleanDeviceName(json.optString("deviceName")),
                        treeUri = treeUri,
                        subfolder = json.optString("subfolder").takeIf { !json.isNull("subfolder") && it.isNotEmpty() },
                        folderName = json.optString("folderName"),
                        folderIdentity = json.getString("folderIdentity"),
                        chainSeen = json.optBoolean("chainSeen"),
                        ghosts = uniqueIds(strings(json.optJSONArray("ghosts")), excluding = deviceId),
                        driveAccount = driveAccount,
                    )
                }
            }
        } catch (error: JSONException) {
            null
        }

        fun cleanDeviceName(name: String): String {
            val kept = name.filter { !it.isISOControl() && it != '�' && Character.getType(it) != Character.FORMAT.toInt() }
            return kept.trim().take(LONGEST_NAME).trim()
        }

        fun isDeviceId(id: String): Boolean =
            id.isNotEmpty() && id.length <= 64 && id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

        fun identity(treeUri: String, subfolder: String?): String {
            val digest = MessageDigest.getInstance("SHA-256").digest("$treeUri\n${subfolder.orEmpty()}".toByteArray())
            return digest.take(16).joinToString("") { "%02x".format(it) }
        }

        fun uniqueIds(ids: List<String>, excluding: String?): List<String> {
            val seen = LinkedHashSet<String>()
            for (id in ids) if (id != excluding && isDeviceId(id)) seen.add(id)
            return seen.toList().takeLast(MOST_GHOSTS)
        }

        internal fun strings(array: JSONArray?): List<String> {
            if (array == null) return emptyList()
            return (0 until minOf(array.length(), 256)).mapNotNull { array.optString(it).takeIf(String::isNotEmpty) }
        }
    }
}

data class SyncFolderPlace(val treeUri: String, val subfolder: String?, val name: String) {
    val identity: String get() = SyncPairing.identity(treeUri, subfolder)
}

class SyncPairingStore(directory: File) {
    val file = File(directory, "pairing.json")

    fun load(): SyncPairing? {
        val bytes = DurableFile.read(file, SyncPairing.LARGEST) ?: return null
        val json = try {
            JSONObject(String(bytes, Charsets.UTF_8))
        } catch (error: JSONException) {
            return null
        }
        return SyncPairing.fromJson(json)
    }

    fun save(pairing: SyncPairing): Boolean = DurableFile.write(file, pairing.toJson().toString().toByteArray(Charsets.UTF_8))

    fun remove(): Boolean = DurableFile.remove(file)
}

data class SyncStopping(val pending: SyncPairing?, val ghosts: List<String>) {
    val deviceIds: List<String> get() = listOfNotNull(pending?.deviceId) + ghosts

    companion object {
        private const val VERSION = 1
        private const val NAME = "stopping.json"

        private fun file(directory: File) = File(directory, NAME)

        fun of(pending: SyncPairing?, ghosts: List<String>) = SyncStopping(pending, SyncPairing.uniqueIds(ghosts, excluding = pending?.deviceId))

        fun load(directory: File): SyncStopping? {
            val bytes = DurableFile.read(file(directory), SyncPairing.LARGEST) ?: return null
            return try {
                val json = JSONObject(String(bytes, Charsets.UTF_8))
                if (json.getInt("version") != VERSION) return null
                val pending = json.optJSONObject("pending")?.let(SyncPairing::fromJson)
                of(pending, SyncPairing.strings(json.optJSONArray("ghosts")))
            } catch (error: JSONException) {
                null
            }
        }

        fun record(pairing: SyncPairing, directory: File): Boolean {
            val previous = load(directory)
            return of(pairing, (previous?.deviceIds ?: emptyList()) + pairing.ghosts).save(directory)
        }

        fun ghost(ids: List<String>, directory: File): Boolean {
            if (ids.isEmpty()) return true
            val previous = load(directory)
            return of(previous?.pending, (previous?.ghosts ?: emptyList()) + ids).save(directory)
        }

        fun landed(deviceId: String, directory: File): Boolean {
            val previous = load(directory) ?: return true
            if (previous.pending?.deviceId != deviceId) return true
            return of(null, previous.ghosts).save(directory)
        }

        fun clear(directory: File): Boolean = DurableFile.remove(file(directory))
    }

    fun save(directory: File): Boolean {
        if (pending == null && ghosts.isEmpty()) return clear(directory)
        val json = JSONObject()
            .put("version", VERSION)
            .put("pending", pending?.toJson() ?: JSONObject.NULL)
            .put("ghosts", JSONArray(ghosts))
        return DurableFile.write(file(directory), json.toString().toByteArray(Charsets.UTF_8))
    }
}
