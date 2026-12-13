package com.ardia.android.sync

import java.io.File
import java.security.MessageDigest
import org.json.JSONArray
import org.json.JSONTokener
import org.json.JSONException
import org.json.JSONObject

sealed interface ExpoSyncFolder {
    data class Tree(val treeUri: String, val subfolder: String?, val name: String) : ExpoSyncFolder

    data class Drive(val account: String) : ExpoSyncFolder

    data object Path : ExpoSyncFolder
}

data class ExpoSyncMeta(
    val deviceId: String? = null,
    val deviceName: String? = null,
    val folder: ExpoSyncFolder? = null,
    val enabled: Boolean = false,
    val outOfSync: Boolean = false,
    val chainSeen: Boolean = false,
    val retiringDeviceId: String? = null,
) {
    val paired: Boolean get() = enabled || deviceId != null || retiringDeviceId != null

    val treeUri: String? get() = (folder as? ExpoSyncFolder.Tree)?.treeUri

    val deviceIds: Set<String> get() = setOfNotNull(deviceId, retiringDeviceId)
}

sealed interface LegacyExpoSync {
    data object Absent : LegacyExpoSync

    data object PendingInbox : LegacyExpoSync

    data object Unreadable : LegacyExpoSync

    data class Present(
        val folders: Set<String>,
        val holdsSync: Boolean,
        val meta: ExpoSyncMeta? = null,
        val fingerprint: String = "",
    ) : LegacyExpoSync

    val blocksPairing: Boolean get() = this == PendingInbox || this == Unreadable || (this is Present && holdsSync)

    fun holdsFolder(treeUri: String): Boolean = when (this) {
        Absent -> false
        PendingInbox, Unreadable -> true
        is Present -> treeUri in folders
    }

    companion object {
        const val INBOX_PROBLEM = "Sync is paused because the previous version of Ardia still has changes to apply. You can keep browsing."
        const val UNREADABLE_PROBLEM =
            "Ardia can’t read the sync settings left by the previous version of the app, so sync can’t be set up on this phone yet. Browsing works as usual."
        const val HELD_PROBLEM =
            "Sync is paused to protect changes from the previous version of Ardia. You can keep browsing."

        const val SYNC_DIRECTORY = "Sync"
        private const val PICKS_DIRECTORY = "PhoneSync"
        private const val PICKS_FILE = "folder-picks.json"
        const val META_FILE = "sync.json"
        private const val KEYS_DIRECTORY = "Keys"
        private const val KEY_PREFIX = "sync-key-"
        const val STATE_FILE = "sync-state.nns"
        const val JOURNAL_FILE = "sync-journal.nns"
        const val FRESH_FILE = "sync-fresh.json"
        val LOCAL_FILES = listOf(STATE_FILE, JOURNAL_FILE, FRESH_FILE)
        private val SYNC_DATA = LOCAL_FILES.toSet()
        private const val LARGEST = 256 * 1024
        private const val LARGEST_KEY_BOX = 4 * 1024

        fun read(noBackup: File): LegacyExpoSync {
            val phone = File(noBackup, PICKS_DIRECTORY)
            if (File(phone, "inbox.json.problem").exists()) return Unreadable
            val inbox = File(phone, "inbox.json")
            if (inbox.exists()) {
                val bytes = DurableFile.read(inbox, LARGEST) ?: return Unreadable
                val entries = try {
                    val parser = JSONTokener(String(bytes, Charsets.UTF_8))
                    val list = when (val root = parser.nextValue()) {
                        is JSONArray -> root
                        is JSONObject -> root.optJSONArray("entries") ?: return Unreadable
                        else -> return Unreadable
                    }
                    if (parser.nextClean() != 0.toChar()) return Unreadable
                    list
                } catch (error: JSONException) {
                    return Unreadable
                }
                if (entries.length() > 0) return PendingInbox
            }
            val picks = readPicks(File(File(noBackup, PICKS_DIRECTORY), PICKS_FILE)) ?: return Unreadable
            val directory = File(noBackup, SYNC_DIRECTORY)
            if (!directory.exists()) return if (picks.isEmpty()) Absent else Present(picks, holdsSync = false)
            val names = directory.list() ?: return Unreadable
            val keys = File(directory, KEYS_DIRECTORY)
            val keysHeld = when {
                !keys.exists() -> false
                else -> (keys.list() ?: return Unreadable).isNotEmpty()
            }
            val dataHeld = keysHeld || names.any { it in SYNC_DATA }
            if (META_FILE !in names) return if (dataHeld) Unreadable else Present(picks, holdsSync = false)
            val meta = readMeta(File(directory, META_FILE)) ?: return Unreadable
            val fingerprint = fingerprint(directory) ?: return Unreadable
            return Present(picks + listOfNotNull(meta.treeUri), holdsSync = dataHeld || meta.paired, meta = meta, fingerprint = fingerprint)
        }

        fun problem(legacy: LegacyExpoSync): String? = when {
            legacy == PendingInbox -> INBOX_PROBLEM
            legacy == Unreadable -> UNREADABLE_PROBLEM
            legacy.blocksPairing -> HELD_PROBLEM
            else -> null
        }

        fun localFile(noBackup: File, name: String): File = File(File(noBackup, SYNC_DIRECTORY), name)

        fun keyBox(noBackup: File, deviceId: String): ByteArray? {
            if (!SyncPairing.isDeviceId(deviceId)) return null
            return DurableFile.read(File(File(File(noBackup, SYNC_DIRECTORY), KEYS_DIRECTORY), KEY_PREFIX + deviceId), LARGEST_KEY_BOX)
        }

        private fun fingerprint(directory: File): String? {
            val digest = MessageDigest.getInstance("SHA-256")
            for (name in listOf(META_FILE) + LOCAL_FILES) {
                val file = File(directory, name)
                digest.update(name.toByteArray(Charsets.UTF_8))
                if (!file.exists()) {
                    digest.update(0)
                    continue
                }
                val part = DurableFile.digest(file) ?: return null
                digest.update(1)
                digest.update(part)
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }

        private fun readMeta(file: File): ExpoSyncMeta? {
            val json = readJson(file) ?: return null
            val enabled = optionalBoolean(json, "enabled") ?: return null
            val outOfSync = optionalBoolean(json, "outOfSync") ?: return null
            val chainSeen = optionalBoolean(json, "chainSeen") ?: return null
            val folder = if (!json.has("folder") || json.isNull("folder")) {
                null
            } else {
                readFolder(json.optJSONObject("folder") ?: return null) ?: return null
            }
            return ExpoSyncMeta(
                deviceId = optionalString(json, "deviceId"),
                deviceName = optionalString(json, "deviceName"),
                folder = folder,
                enabled = enabled,
                outOfSync = outOfSync,
                chainSeen = chainSeen,
                retiringDeviceId = optionalString(json, "retiringDeviceId"),
            )
        }

        private fun readFolder(folder: JSONObject): ExpoSyncFolder? = when (folder.optString("type")) {
            "tree" -> optionalString(folder, "treeUri")?.let { tree ->
                ExpoSyncFolder.Tree(tree, optionalString(folder, "subfolder"), optionalString(folder, "name").orEmpty())
            }
            "drive" -> optionalString(folder, "account")?.let(ExpoSyncFolder::Drive)
            "path" -> ExpoSyncFolder.Path
            else -> null
        }

        private fun readPicks(file: File): Set<String>? {
            if (!file.exists()) return emptySet()
            val json = readJson(file) ?: return null
            val list = json.optJSONArray("picks") ?: return null
            val trees = LinkedHashSet<String>()
            for (index in 0 until list.length()) {
                val pick = list.optJSONObject(index) ?: return null
                trees += optionalString(pick, "tree") ?: return null
            }
            return trees
        }

        private fun readJson(file: File): JSONObject? {
            val bytes = DurableFile.read(file, LARGEST) ?: return null
            return try {
                JSONObject(String(bytes, Charsets.UTF_8))
            } catch (error: JSONException) {
                null
            }
        }

        private fun optionalBoolean(json: JSONObject, key: String): Boolean? = when {
            !json.has(key) || json.isNull(key) -> false
            else -> json.opt(key) as? Boolean
        }

        private fun optionalString(json: JSONObject, key: String): String? =
            if (!json.has(key) || json.isNull(key)) null else json.optString(key).takeIf(String::isNotEmpty)
    }
}
