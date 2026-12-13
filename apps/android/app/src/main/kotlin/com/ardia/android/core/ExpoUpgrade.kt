package com.ardia.android.core

import android.content.Context
import android.content.SharedPreferences
import com.ardia.mobile.CoreException
import com.ardia.mobile.ImportCounts
import com.ardia.mobile.LegacyImport
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.Settings
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.channels.FileChannel
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import org.json.JSONObject

sealed interface ExpoDatabase {
    data class Imported(val counts: ImportCounts) : ExpoDatabase
    data object AlreadyImported : ExpoDatabase
    data object NoExpoData : ExpoDatabase
    data object Unreadable : ExpoDatabase
    data object OlderAppPending : ExpoDatabase
}

data class ExpoUpgradeReport(val database: ExpoDatabase, val blockingCarried: Int, val picturesCarried: Int) {
    val expoDataLeftBehind: Boolean get() = database == ExpoDatabase.Unreadable || database == ExpoDatabase.OlderAppPending
}

class ExpoUpgradeFailed(val newer: Boolean, cause: Throwable?) : IOException(if (newer) NEWER_COPY else FAILED_COPY, cause) {
    private companion object {
        const val FAILED_COPY = "Ardia couldn’t finish bringing over your tabs, history and settings. Nothing was lost. Try again."
        const val NEWER_COPY = "Your tabs, history and settings were saved by a newer version of Ardia. Update Ardia to open them."
    }
}

class ExpoFiles(filesDir: File, private val noBackupDir: File, private val appDataDir: File) {
    val databaseFolder = File(filesDir, "SQLite")
    val database = File(databaseFolder, DATABASE)
    val pictureFolder = File(filesDir, "PageSnapshots")

    fun importSource(): File? = database.takeIf { isRealDirectory(databaseFolder) }

    fun olderAppPending(): Boolean = OLDER_APP_SOURCES.any { File(appDataDir, it).exists() } && !olderAppSettled()

    private fun olderAppSettled(): Boolean {
        val marker = File(File(noBackupDir, "PhoneSync"), "legacy-import.json")
        if (!marker.isFile) return false
        return runCatching {
            val json = JSONObject(marker.readText())
            if (json.optInt("version", -1) != OLDER_MARKER_VERSION) return@runCatching false
            when (json.optString("outcome", "imported")) {
                "startedFresh" -> true
                "imported" -> json.optJSONObject("receipt")?.let { validReceipt(it) } ?: false
                else -> false
            }
        }.getOrDefault(false)
    }

    private fun validReceipt(receipt: JSONObject): Boolean {
        val keys = listOf("version", "tabs", "archive", "visits", "preferences")
        if (keys.any { receipt.opt(it) !is Number }) return false
        return receipt.getInt("version") == OLDER_RECEIPT_VERSION && keys.drop(1).all { receipt.getInt(it) >= 0 }
    }

    companion object {
        const val DATABASE = "browser.db"
        private const val OLDER_MARKER_VERSION = 1
        private const val OLDER_RECEIPT_VERSION = 1
        private val OLDER_APP_SOURCES = listOf("databases/browser.db", "shared_prefs/ardia.browser.xml", "shared_prefs/ardia.blocking.xml", "shared_prefs/ardia.reader.xml")

        fun of(context: Context): ExpoFiles {
            val app = context.applicationContext ?: context
            val files = File(app.filesDir.canonicalPath)
            val data = runCatching { app.dataDir }.getOrNull() ?: files.parentFile ?: files
            return ExpoFiles(files, app.noBackupFilesDir, data)
        }

        fun isRealDirectory(folder: File): Boolean = Files.isDirectory(folder.toPath(), LinkOption.NOFOLLOW_LINKS)
    }
}

interface ExpoBlockingPreferences {
    fun values(): Map<String, Any?>

    fun hold(values: Map<String, String>): Boolean
}

class SharedExpoBlockingPreferences(private val preferences: SharedPreferences) : ExpoBlockingPreferences {
    override fun values(): Map<String, Any?> = preferences.all

    override fun hold(values: Map<String, String>): Boolean {
        val editor = preferences.edit()
        for ((key, value) in values) editor.putString(key, value)
        return editor.commit()
    }
}

class ExpoBlockingCarry(
    private val settings: Settings,
    private val preferences: ExpoBlockingPreferences,
    private val receipt: File,
) {
    fun run(): Int {
        if (receipt.isFile) return 0
        val stored = preferences.values()
        val explicit = settings.all().filter { it.isExplicit }.map { it.key }.toSet()
        var carried = 0
        for ((name, key) in FLAGS) {
            val value = stored[name] as? Boolean ?: continue
            if (key in explicit) continue
            settings.set(key, SettingValue.Bool(value))
            carried++
        }
        val held = LinkedHashMap<String, String>()
        for ((name, key) in TEXTS) {
            val value = stored[name] as? String ?: continue
            if (key in explicit) continue
            val kept = try {
                settings.set(key, SettingValue.Text(value))
                (settings.get(key) as? SettingValue.Text)?.v1 == value
            } catch (refused: CoreException.InvalidInput) {
                false
            } catch (refused: CoreException.TooLarge) {
                false
            }
            if (kept) {
                carried++
            } else if (!stored.containsKey(heldLocally(name))) {
                held[heldLocally(name)] = value
            }
        }
        if (held.isNotEmpty()) {
            if (!preferences.hold(held)) throw IOException("couldn’t keep the blocking settings the core refused")
            carried += held.size
        }
        writeDurably(receipt, "carried")
        return carried
    }

    companion object {
        const val RECEIPT = "ExpoBlocking.carried"

        val FLAGS = mapOf(
            "blocking.enabled" to SettingKey.BLOCKING_ENABLED,
            "blocking.ads" to SettingKey.BLOCKING_ADS,
            "blocking.trackers" to SettingKey.BLOCKING_TRACKERS,
            "blocking.cookieBanners" to SettingKey.BLOCKING_COOKIE_BANNERS,
        )
        val TEXTS = mapOf(
            "blocking.exemptHosts" to SettingKey.BLOCKING_EXEMPT_HOSTS,
            "filters.selection" to SettingKey.FILTER_SELECTION,
            "filters.myFilters" to SettingKey.MY_FILTERS,
        )

        fun heldLocally(name: String) = "$name.heldLocally"
    }
}

class ExpoPictureCarry(private val from: File, private val into: File, private val receipt: File) {
    fun run(snapshotFiles: List<String>): Int {
        val previous = if (receipt.isFile) receipt.readLines() else emptyList()
        val names = snapshotFiles.map { File(it).name }.filter(::plainName).toSet()
        val seen = previous.toSet()
        var carried = 0
        if (ExpoFiles.isRealDirectory(from)) {
            if (!into.isDirectory && !into.mkdirs()) throw IOException("couldn’t make the pictures folder")
            for (name in names - seen) {
                val source = File(from, name)
                val target = File(into, name)
                if (target.exists() || !Files.isRegularFile(source.toPath(), LinkOption.NOFOLLOW_LINKS)) continue
                val staged = File(into, ".$name.expo")
                Files.copy(source.toPath(), staged.toPath(), StandardCopyOption.REPLACE_EXISTING)
                moveAtomically(staged, target)
                carried++
            }
        }
        if (!receipt.exists() || !seen.containsAll(names)) writeDurably(receipt, (seen + names).joinToString("\n"))
        return carried
    }

    private fun plainName(name: String) = name.length in 1..128 && !name.startsWith(".") && name.all { it.isLetterOrDigit() || it in "-_." }

    companion object {
        const val RECEIPT = "ExpoPictures.carried"
    }
}

object ExpoUpgrades {
    const val ATTEMPTS = 2

    suspend fun run(
        olderAppPending: Boolean,
        importLegacy: suspend () -> LegacyImport,
        carryBlocking: () -> Int,
        carryPictures: suspend () -> Int,
    ): ExpoUpgradeReport {
        if (olderAppPending) return ExpoUpgradeReport(ExpoDatabase.OlderAppPending, 0, 0)
        val database = importDatabase(importLegacy)
        val blocking = carried(carryBlocking)
        val pictures = when (database) {
            is ExpoDatabase.Imported, ExpoDatabase.AlreadyImported -> runCatching { carryPictures() }.getOrDefault(0)
            else -> 0
        }
        return ExpoUpgradeReport(database, blocking, pictures)
    }

    private suspend fun importDatabase(importLegacy: suspend () -> LegacyImport): ExpoDatabase {
        var failure: CoreException? = null
        for (attempt in 1..ATTEMPTS) {
            val outcome = try {
                importLegacy()
            } catch (error: CoreException) {
                failure = error
                continue
            }
            return when (outcome) {
                is LegacyImport.Imported -> ExpoDatabase.Imported(outcome.counts)
                is LegacyImport.AlreadyImported -> ExpoDatabase.AlreadyImported
                is LegacyImport.NothingToImport -> ExpoDatabase.NoExpoData
                is LegacyImport.Unreadable -> ExpoDatabase.Unreadable
                is LegacyImport.Newer -> throw ExpoUpgradeFailed(newer = true, cause = null)
            }
        }
        throw ExpoUpgradeFailed(newer = false, cause = failure)
    }

    private fun carried(carry: () -> Int): Int = try {
        carry()
    } catch (error: CoreException) {
        throw ExpoUpgradeFailed(newer = false, cause = error)
    } catch (error: IOException) {
        throw ExpoUpgradeFailed(newer = false, cause = error)
    }
}

internal fun writeDurably(file: File, text: String) {
    val folder = file.parentFile ?: throw IOException("the receipt has no folder")
    if (!folder.isDirectory && !folder.mkdirs()) throw IOException("couldn’t make the receipt’s folder")
    val staged = File(folder, ".${file.name}.partial")
    FileOutputStream(staged).use { out ->
        out.write(text.toByteArray(Charsets.UTF_8))
        out.fd.sync()
    }
    moveAtomically(staged, file)
    runCatching { FileChannel.open(folder.toPath(), StandardOpenOption.READ).use { it.force(true) } }
}

private fun moveAtomically(from: File, to: File) {
    try {
        Files.move(from.toPath(), to.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
    } catch (unsupported: AtomicMoveNotSupportedException) {
        Files.move(from.toPath(), to.toPath(), StandardCopyOption.REPLACE_EXISTING)
    }
}
