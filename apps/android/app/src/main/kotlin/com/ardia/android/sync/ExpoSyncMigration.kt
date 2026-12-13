package com.ardia.android.sync

import java.io.File

enum class ExpoBrowsingImport { READY, PENDING, FAILED, MISSING }

enum class ExpoKeyAdoption { ADOPTED, GONE, UNAVAILABLE, CONFLICT }

fun interface ExpoKeyAdopter {
    fun adopt(deviceId: String, box: ByteArray): ExpoKeyAdoption
}

interface ExpoSyncRecords {
    fun hasPairing(): Boolean
    fun savePairing(pairing: SyncPairing): Boolean
    fun stoppingDeviceId(): String?
    fun recordStopping(pairing: SyncPairing): Boolean
    fun ghost(deviceIds: List<String>): Boolean
}

sealed interface ExpoSyncPlan {
    data object NothingToDo : ExpoSyncPlan
    data class Adopt(val pairing: SyncPairing) : ExpoSyncPlan
    data class Retire(val pairing: SyncPairing) : ExpoSyncPlan
    data class Lose(val deviceIds: List<String>) : ExpoSyncPlan
    data class Hold(val problem: String) : ExpoSyncPlan
}

sealed interface ExpoSyncOutcome {
    data object NothingToDo : ExpoSyncOutcome
    data class Migrated(val pairing: SyncPairing) : ExpoSyncOutcome
    data class Retiring(val pairing: SyncPairing) : ExpoSyncOutcome
    data class Lost(val problem: String) : ExpoSyncOutcome
    data class Held(val problem: String) : ExpoSyncOutcome
}

class ExpoSyncMigration(
    private val noBackup: File,
    private val directory: File,
    private val stateDirectory: File,
    private val keys: ExpoKeyAdopter,
    private val records: ExpoSyncRecords,
    private val isDriveAccount: (String) -> Boolean,
) {
    private val markerFile = File(directory, MARKER_FILE)

    fun run(legacy: LegacyExpoSync, browsing: ExpoBrowsingImport, defaultName: String): ExpoSyncOutcome {
        val present = when (legacy) {
            LegacyExpoSync.Absent -> return ExpoSyncOutcome.NothingToDo
            LegacyExpoSync.PendingInbox -> return ExpoSyncOutcome.Held(LegacyExpoSync.INBOX_PROBLEM)
            LegacyExpoSync.Unreadable -> return ExpoSyncOutcome.Held(LegacyExpoSync.UNREADABLE_PROBLEM)
            is LegacyExpoSync.Present -> legacy
        }
        if (!present.holdsSync) return ExpoSyncOutcome.NothingToDo
        val meta = present.meta ?: return ExpoSyncOutcome.Held(LegacyExpoSync.UNREADABLE_PROBLEM)
        val marker = Marker.load(markerFile)
        if (marker == null && markerFile.exists()) return ExpoSyncOutcome.Held(CONFLICT_PROBLEM)
        if (marker != null && marker.fingerprint == present.fingerprint && marker.phase != Phase.ADOPTING) return ExpoSyncOutcome.NothingToDo
        if (marker != null && marker.fingerprint != present.fingerprint && marker.phase != Phase.NOTHING) {
            return ExpoSyncOutcome.Held(CHANGED_PROBLEM)
        }
        val resuming = marker?.phase == Phase.ADOPTING
        return when (val plan = plan(meta, defaultName, isDriveAccount)) {
            ExpoSyncPlan.NothingToDo -> {
                Marker(Phase.NOTHING, present.fingerprint, "").save(markerFile)
                ExpoSyncOutcome.NothingToDo
            }
            is ExpoSyncPlan.Hold -> ExpoSyncOutcome.Held(plan.problem)
            is ExpoSyncPlan.Lose -> lose(plan.deviceIds, present.fingerprint)
            is ExpoSyncPlan.Adopt -> when (browsing) {
                ExpoBrowsingImport.READY -> adopt(plan.pairing, present.fingerprint, retiring = false, resuming = resuming)
                ExpoBrowsingImport.PENDING -> ExpoSyncOutcome.Held(IMPORT_PENDING_PROBLEM)
                ExpoBrowsingImport.FAILED -> ExpoSyncOutcome.Held(IMPORT_FAILED_PROBLEM)
                ExpoBrowsingImport.MISSING -> ExpoSyncOutcome.Held(IMPORT_MISSING_PROBLEM)
            }
            is ExpoSyncPlan.Retire -> adopt(plan.pairing, present.fingerprint, retiring = true, resuming = resuming)
        }
    }

    fun refusal(legacy: LegacyExpoSync): String? {
        if (legacy is LegacyExpoSync.Present && legacy.holdsSync && isSettled(legacy)) return null
        return LegacyExpoSync.problem(legacy)
    }

    fun isSettled(legacy: LegacyExpoSync.Present): Boolean {
        val marker = Marker.load(markerFile) ?: return false
        return marker.fingerprint == legacy.fingerprint && marker.phase != Phase.ADOPTING
    }

    fun guard(pairing: SyncPairing, legacy: LegacyExpoSync, retiring: Boolean = false): String? {
        val marker = Marker.load(markerFile)
        if (marker == null && markerFile.exists()) return CONFLICT_PROBLEM
        if (legacy == LegacyExpoSync.PendingInbox) return LegacyExpoSync.INBOX_PROBLEM
        if (legacy == LegacyExpoSync.Unreadable) return LegacyExpoSync.UNREADABLE_PROBLEM
        val present = legacy as? LegacyExpoSync.Present
        if (marker == null || marker.deviceId != pairing.deviceId) {
            return if (present?.meta?.deviceIds?.contains(pairing.deviceId) == true) CONFLICT_PROBLEM else null
        }
        if (present == null || marker.fingerprint != present.fingerprint) return CHANGED_PROBLEM
        return when (marker.phase) {
            Phase.MIGRATED -> null
            Phase.RETIRING -> if (retiring) null else CONFLICT_PROBLEM
            Phase.ADOPTING -> if (marker.copy(phase = if (retiring) Phase.RETIRING else Phase.MIGRATED).save(markerFile)) null else SAVE_PROBLEM
            else -> CONFLICT_PROBLEM
        }
    }

    private fun lose(deviceIds: List<String>, fingerprint: String): ExpoSyncOutcome {
        if (!records.ghost(deviceIds)) return ExpoSyncOutcome.Held(SAVE_PROBLEM)
        Marker(Phase.LOST, fingerprint, deviceIds.firstOrNull().orEmpty()).save(markerFile)
        return ExpoSyncOutcome.Lost(LOST_PROBLEM)
    }

    private fun adopt(pairing: SyncPairing, fingerprint: String, retiring: Boolean, resuming: Boolean): ExpoSyncOutcome {
        val deviceId = pairing.deviceId
        if (records.hasPairing()) return ExpoSyncOutcome.Held(CONFLICT_PROBLEM)
        val stopping = records.stoppingDeviceId()
        if (resuming && retiring && stopping == deviceId) return finish(Phase.RETIRING, fingerprint, deviceId, ExpoSyncOutcome.Retiring(pairing))
        if (stopping != null) return ExpoSyncOutcome.Held(CONFLICT_PROBLEM)
        if (LegacyExpoSync.LOCAL_FILES.any { !matchesNative(it) }) return ExpoSyncOutcome.Held(CONFLICT_PROBLEM)
        val box = LegacyExpoSync.keyBox(noBackup, deviceId) ?: return lose(listOf(deviceId) + pairing.ghosts, fingerprint)
        when (keys.adopt(deviceId, box)) {
            ExpoKeyAdoption.ADOPTED -> Unit
            ExpoKeyAdoption.GONE -> return lose(listOf(deviceId) + pairing.ghosts, fingerprint)
            ExpoKeyAdoption.UNAVAILABLE -> return ExpoSyncOutcome.Held(KEY_UNAVAILABLE_PROBLEM)
            ExpoKeyAdoption.CONFLICT -> return ExpoSyncOutcome.Held(CONFLICT_PROBLEM)
        }
        if (!Marker(Phase.ADOPTING, fingerprint, deviceId).save(markerFile)) return ExpoSyncOutcome.Held(SAVE_PROBLEM)
        for (name in LegacyExpoSync.LOCAL_FILES) {
            val from = LegacyExpoSync.localFile(noBackup, name)
            val to = File(stateDirectory, name)
            if (!from.exists() || to.exists()) continue
            if (!DurableFile.copy(from, to)) return ExpoSyncOutcome.Held(SAVE_PROBLEM)
        }
        if (LegacyExpoSync.LOCAL_FILES.any { !matchesNative(it) }) return ExpoSyncOutcome.Held(SAVE_PROBLEM)
        return if (retiring) {
            if (!records.recordStopping(pairing)) return ExpoSyncOutcome.Held(SAVE_PROBLEM)
            finish(Phase.RETIRING, fingerprint, deviceId, ExpoSyncOutcome.Retiring(pairing))
        } else {
            if (!records.savePairing(pairing)) return ExpoSyncOutcome.Held(SAVE_PROBLEM)
            finish(Phase.MIGRATED, fingerprint, deviceId, ExpoSyncOutcome.Migrated(pairing))
        }
    }

    private fun finish(phase: Phase, fingerprint: String, deviceId: String, outcome: ExpoSyncOutcome): ExpoSyncOutcome {
        Marker(phase, fingerprint, deviceId).save(markerFile)
        return outcome
    }

    private fun matchesNative(name: String): Boolean {
        val native = File(stateDirectory, name)
        if (!native.exists()) return true
        val expo = LegacyExpoSync.localFile(noBackup, name)
        if (!expo.exists()) return false
        val mine = DurableFile.digest(native) ?: return false
        val theirs = DurableFile.digest(expo) ?: return false
        return mine.contentEquals(theirs)
    }

    enum class Phase(val word: String) {
        ADOPTING("adopting"),
        MIGRATED("migrated"),
        RETIRING("retiring"),
        LOST("lost"),
        NOTHING("nothing"),
    }

    data class Marker(val phase: Phase, val fingerprint: String, val deviceId: String) {
        fun save(file: File): Boolean =
            DurableFile.write(file, listOf(VERSION, phase.word, fingerprint, deviceId).joinToString("\n").toByteArray(Charsets.UTF_8))

        companion object {
            private const val VERSION = "1"

            fun load(file: File): Marker? {
                val text = DurableFile.read(file, 1024)?.toString(Charsets.UTF_8) ?: return null
                val lines = text.split("\n")
                if (lines.size != 4 || lines[0] != VERSION) return null
                val phase = Phase.entries.firstOrNull { it.word == lines[1] } ?: return null
                if (lines[2].isEmpty()) return null
                return Marker(phase, lines[2], lines[3])
            }
        }
    }

    companion object {
        const val MARKER_FILE = "expo-sync.handled"
        val SUBFOLDERS = setOf("Ardia Sync", "Netnyahoo Sync")

        const val CHANGED_PROBLEM =
            "Sync is paused because the previous version of Ardia changed its sync data after this version took over. Ardia won’t pick one copy over the other on its own. Browsing works as usual."
        const val CONFLICT_PROBLEM =
            "Sync is paused because this phone has sync data from both the previous version of Ardia and this one, and Ardia won’t pick one on its own. Browsing works as usual."
        const val IMPORT_PENDING_PROBLEM =
            "Sync will resume after Ardia finishes bringing over your tabs and history from the previous version. Reopen Ardia to finish."
        const val IMPORT_FAILED_PROBLEM =
            "Sync is paused because Ardia couldn’t bring over your tabs and history from the previous version, and syncing now would remove them from your other devices. Browsing works as usual."
        const val IMPORT_MISSING_PROBLEM =
            "Sync is paused because the tabs and history from the previous version of Ardia aren’t on this phone, and syncing now would remove them from your other devices. Browsing works as usual."
        const val KEY_UNAVAILABLE_PROBLEM =
            "This phone’s secure storage isn’t ready, so sync from the previous version of Ardia can’t continue yet. Unlock your phone and reopen Ardia."
        const val SAVE_PROBLEM =
            "Ardia couldn’t finish moving sync over from the previous version. Nothing was lost. Reopen Ardia to try again."
        const val LOST_PROBLEM =
            "Sync from the previous version of Ardia couldn’t carry over to this phone. Connect again with your recovery phrase. Changes this phone hadn’t synced yet stay with the previous version’s files."

        fun plan(meta: ExpoSyncMeta, defaultName: String, isDriveAccount: (String) -> Boolean): ExpoSyncPlan {
            if (!meta.enabled) {
                val retiring = meta.retiringDeviceId ?: return ExpoSyncPlan.NothingToDo
                if (!SyncPairing.isDeviceId(retiring)) return ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM)
                return when (val place = place(meta.folder, isDriveAccount)) {
                    is Place.Found -> ExpoSyncPlan.Retire(pairing(retiring, meta, emptyList(), place.location, place.identity, defaultName))
                    Place.Unsupported -> ExpoSyncPlan.Lose(listOf(retiring))
                    Place.Unreadable -> ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM)
                }
            }
            val deviceId = meta.deviceId?.takeIf(SyncPairing::isDeviceId) ?: return ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM)
            val retiring = meta.retiringDeviceId
            if (retiring != null && !SyncPairing.isDeviceId(retiring)) return ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM)
            val ghosts = SyncPairing.uniqueIds(listOfNotNull(retiring), excluding = deviceId)
            if (meta.outOfSync) return ExpoSyncPlan.Lose(listOf(deviceId) + ghosts)
            return when (val place = place(meta.folder, isDriveAccount)) {
                is Place.Found -> ExpoSyncPlan.Adopt(pairing(deviceId, meta, ghosts, place.location, place.identity, defaultName))
                Place.Unsupported -> ExpoSyncPlan.Lose(listOf(deviceId) + ghosts)
                Place.Unreadable -> ExpoSyncPlan.Hold(LegacyExpoSync.UNREADABLE_PROBLEM)
            }
        }

        fun expoTreeIdentity(treeUri: String, subfolder: String?): String =
            "[" + quoted(treeUri) + "," + (subfolder?.let(::quoted) ?: "null") + "]"

        private sealed interface Place {
            data class Found(val location: SyncLocation, val identity: String) : Place
            data object Unsupported : Place
            data object Unreadable : Place
        }

        private fun place(folder: ExpoSyncFolder?, isDriveAccount: (String) -> Boolean): Place = when (folder) {
            null -> Place.Unreadable
            ExpoSyncFolder.Path -> Place.Unsupported
            is ExpoSyncFolder.Drive -> {
                if (isDriveAccount(folder.account)) {
                    val location = SyncLocation.Drive(folder.account)
                    Place.Found(location, location.identity)
                } else {
                    Place.Unreadable
                }
            }
            is ExpoSyncFolder.Tree -> {
                val subfolder = folder.subfolder
                if (!plain(folder.treeUri) || (subfolder != null && subfolder !in SUBFOLDERS)) {
                    Place.Unreadable
                } else {
                    val name = SyncPairing.cleanDeviceName(subfolder ?: folder.name).ifEmpty { "Sync folder" }
                    Place.Found(SyncLocation.Folder(SyncFolderPlace(folder.treeUri, subfolder, name)), expoTreeIdentity(folder.treeUri, subfolder))
                }
            }
        }

        private fun pairing(
            deviceId: String,
            meta: ExpoSyncMeta,
            ghosts: List<String>,
            location: SyncLocation,
            identity: String,
            defaultName: String,
        ): SyncPairing {
            val name = SyncPairing.cleanDeviceName(meta.deviceName.orEmpty()).ifEmpty { defaultName }
            val placed = SyncPairing(
                deviceId = deviceId,
                deviceName = name,
                treeUri = "",
                subfolder = null,
                folderName = "",
                folderIdentity = "",
                chainSeen = meta.chainSeen || location is SyncLocation.Drive,
                ghosts = ghosts,
            ).at(location)
            return placed.copy(folderIdentity = identity)
        }

        private fun plain(text: String): Boolean = text.isNotEmpty() && text.length <= 4096 && text.all { it in ' '..'~' && it != '"' && it != '\\' }

        private fun quoted(text: String): String = "\"" + text + "\""
    }
}
