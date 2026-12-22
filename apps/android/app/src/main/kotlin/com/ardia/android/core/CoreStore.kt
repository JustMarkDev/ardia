package com.ardia.android.core

import android.content.Context
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import com.ardia.mobile.Bookmarks
import com.ardia.mobile.ArchiveCursor
import com.ardia.mobile.CancelToken
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreEvent
import com.ardia.mobile.CoreException
import com.ardia.mobile.Downloads
import com.ardia.mobile.History
import com.ardia.mobile.LogLevel
import com.ardia.mobile.Omnibox
import com.ardia.mobile.ReadingList
import com.ardia.mobile.SearchConfig
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.Settings
import com.ardia.mobile.Space
import com.ardia.mobile.StorageCode
import com.ardia.mobile.SuggestOptions
import com.ardia.mobile.SuggestResult
import com.ardia.mobile.Tab
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabGroup
import com.ardia.mobile.TabGroups
import com.ardia.mobile.Tabs
import com.ardia.mobile.TabsChange
import com.ardia.mobile.TabsSnapshot
import com.ardia.mobile.coreVersion
import com.ardia.mobile.setLogger
import com.ardia.mobile.kit.LogcatCoreLogger
import java.io.File
import java.util.concurrent.atomic.AtomicLong

class CoreStore internal constructor(
    val core: Core,
    private val scope: CoroutineScope,
    val expoUpgrade: ExpoUpgradeReport,
    private val tabsCache: TabsSnapshotCache = TabsSnapshotCache(core.tabs()),
) {
    val tabs: Tabs = core.tabs()
    val history: History = core.history()
    val bookmarks: Bookmarks = core.bookmarks()
    val downloads: Downloads = core.downloads()
    val settings: Settings = core.settings()
    val omnibox: Omnibox = core.omnibox()
    val readingList: ReadingList = core.readingList()
    val tabGroups: TabGroups = core.tabGroups()
    val version: String = coreVersion()

    private val snapshotState = MutableStateFlow(tabsCache.current())
    val snapshot: StateFlow<TabsSnapshot> = snapshotState.asStateFlow()

    private val groupState = MutableStateFlow(readGroups())
    val groups: StateFlow<List<TabGroup>> = groupState.asStateFlow()

    private val explicitState = MutableStateFlow<Set<SettingKey>>(emptySet())
    val explicitSettings: StateFlow<Set<SettingKey>> = explicitState.asStateFlow()
    private val settingState = MutableStateFlow(readSettings())
    val settingValues: StateFlow<Map<SettingKey, SettingValue>> = settingState.asStateFlow()

    private val spaceState = MutableStateFlow(tabs.spaces())
    val spaces: StateFlow<List<Space>> = spaceState.asStateFlow()

    private val historyState = MutableStateFlow(0L)
    val historyRevision: StateFlow<Long> = historyState.asStateFlow()

    private val unlistedIconsState = MutableStateFlow(0L)
    val unlistedIconsRevision: StateFlow<Long> = unlistedIconsState.asStateFlow()

    private val bookmarkState = MutableStateFlow(0L)
    val bookmarkRevision: StateFlow<Long> = bookmarkState.asStateFlow()

    private val downloadState = MutableStateFlow(0L)
    val downloadRevision: StateFlow<Long> = downloadState.asStateFlow()

    private val readingState = MutableStateFlow(0L)
    val readingRevision: StateFlow<Long> = readingState.asStateFlow()

    fun noteReadingListChanged() {
        readingState.value += 1
    }

    private val problemState = MutableStateFlow<StorageCode?>(null)
    val storageProblem: StateFlow<StorageCode?> = problemState.asStateFlow()

    private var listening: Job? = null

    fun start() {
        configureSearch()
        if (listening != null) return
        val events = core.events()
        listening = scope.launch(Dispatchers.IO) {
            while (true) {
                val event = runCatching { events.next() }.getOrNull() ?: break
                when (event) {
                    is CoreEvent.TabsChanged -> {
                        val patched = event.change?.let(tabsCache::patch)
                        if (patched != null) publishSnapshot(patched) else refreshTabs()
                    }
                    is CoreEvent.SettingsChanged -> {
                        settingState.value = readSettings()
                        if (event.keys.contains(SettingKey.SEARCH_ENGINE)) configureSearch()
                    }
                    is CoreEvent.HistoryChanged -> historyState.value += 1
                    is CoreEvent.IconsUnlisted -> unlistedIconsState.value += 1
                    is CoreEvent.BookmarksChanged -> bookmarkState.value += 1
                    is CoreEvent.DownloadsChanged -> downloadState.value += 1
                    is CoreEvent.SpacesChanged -> spaceState.value = tabs.spaces()
                    is CoreEvent.StorageProblem -> problemState.value = event.code
                    is CoreEvent.Resync -> refreshAll()
                    else -> Unit
                }
            }
        }
    }

    fun currentTabsSnapshot(): TabsSnapshot = tabsCache.current()

    private val groupGeneration = AtomicLong(0L)

    private fun publishGroups(generation: Long, groups: List<TabGroup>) {
        if (groupGeneration.get() == generation) groupState.value = groups
    }

    fun refreshTabs() {
        publishSnapshot(tabsCache.current())
        spaceState.value = tabs.spaces()
        val gen = groupGeneration.incrementAndGet()
        publishGroups(gen, readGroups())
    }

    private fun readGroups(): List<TabGroup> = runCatching { tabGroups.list() }.getOrDefault(emptyList())

    fun changeGroups(change: (TabGroups) -> Boolean): Boolean = attemptGroups(change) ?: false

    fun <T> attemptGroups(change: (TabGroups) -> T): T? {
        val result = try {
            change(tabGroups)
        } catch (error: CoreException) {
            Log.w(TAG, "tab groups change failed: $error")
            null
        }
        val gen = groupGeneration.incrementAndGet()
        publishGroups(gen, readGroups())
        return result
    }

    private fun refreshAll() {
        tabsCache.invalidate()
        refreshTabs()
        settingState.value = readSettings()
        historyState.value += 1
        unlistedIconsState.value += 1
        bookmarkState.value += 1
        downloadState.value += 1
        readingState.value += 1
    }

    @Volatile
    private var deckOrderCache: Triple<ULong, Boolean, List<Tab>>? = null

    fun deckOrderFor(snapshot: TabsSnapshot): List<Tab> {
        val grid = flag(SettingKey.DECK_GRID)
        val cached = deckOrderCache
        if (cached != null && cached.first == snapshot.revision && cached.second == grid) return cached.third
        val ordered = runCatching { if (grid) tabs.deckOrder() else tabs.stackOrder() }.getOrElse { return snapshot.open + snapshot.privates }
        deckOrderCache = Triple(snapshot.revision, grid, ordered)
        return ordered
    }

    fun apply(action: TabAction): TabsChange? = try {
        val (change, next) = tabsCache.apply(action, System.currentTimeMillis())
        publishSnapshot(next)
        if (action !is TabAction.Select && action !is TabAction.Update) {
            val gen = groupGeneration.incrementAndGet()
            scope.launch(Dispatchers.IO) { publishGroups(gen, readGroups()) }
        }
        change
    } catch (error: CoreException) {
        Log.w(TAG, "tabs.apply failed: $error")
        null
    }

    private fun publishSnapshot(next: TabsSnapshot) {
        snapshotState.update { current ->
            if (next.revision < current.revision || next == current) current else next
        }
    }

    private fun readSettings(): Map<SettingKey, SettingValue> {
        val all = settings.all()
        val explicit = all.filter { it.isExplicit }.map { it.key }.toSet()
        explicitState.value = explicit
        val mapped = all.associate { it.key to it.value }.toMutableMap()
        if (SettingKey.AUTO_ARCHIVE_INTERVAL !in explicit) {
            mapped[SettingKey.AUTO_ARCHIVE_INTERVAL] = SettingValue.Text("never")
        }
        return mapped
    }

    fun isExplicit(key: SettingKey): Boolean = key in explicitState.value

    fun setting(key: SettingKey): SettingValue = settingState.value[key] ?: settings.get(key)

    fun flag(key: SettingKey): Boolean = (setting(key) as? SettingValue.Bool)?.v1 ?: false

    fun optionalFlag(key: SettingKey): Boolean? = (setting(key) as? SettingValue.Bool)?.v1

    fun text(key: SettingKey): String? = (setting(key) as? SettingValue.Text)?.v1

    fun number(key: SettingKey): Double? = (setting(key) as? SettingValue.Number)?.v1

    fun set(key: SettingKey, value: SettingValue) {
        try {
            settings.set(key, value)
            settingState.value = readSettings()
        } catch (error: CoreException) {
            Log.w(TAG, "settings.set ${key.name} failed: $error")
        }
    }

    fun setFlag(key: SettingKey, on: Boolean) = set(key, SettingValue.Bool(on))

    fun setText(key: SettingKey, text: String) = set(key, SettingValue.Text(text))

    fun setNumber(key: SettingKey, value: Double) = set(key, SettingValue.Number(value))

    fun configureSearch() {
        val engine = text(SettingKey.SEARCH_ENGINE) ?: "google"
        val config = SearchConfig(engineId = engine, customEngines = emptyList(), websiteFirst = true, switchToOpenTab = true)
        try {
            omnibox.configure(config)
        } catch (error: CoreException) {
            runCatching { omnibox.configure(config.copy(engineId = "google")) }
        }
    }

    suspend fun suggest(query: String, options: SuggestOptions, cancel: CancelToken? = null): SuggestResult {
        currentCoroutineContext().ensureActive()
        if (cancel?.isCancelled() != true) {
            omnibox.suggestWarm(query, options)?.let { return it }
        }
        return omnibox.suggest(query, options, cancel)
    }

    suspend fun maintain() {
        runCatching { core.prune() }
        runCatching { core.checkpoint() }
    }

    companion object {
        private const val TAG = "ArdiaCore"

        suspend fun open(context: Context, scope: CoroutineScope): CoreStore = withContext(Dispatchers.IO) {
            setLogger(LogcatCoreLogger(), LogLevel.INFO)
            val dataDir = File(context.filesDir, "core").apply { mkdirs() }
            val groupDir = File(context.filesDir, "group").apply { mkdirs() }
            val expo = ExpoFiles.of(context)
            val olderAppPending = expo.olderAppPending()
            val config = CoreConfig(
                dataDir = dataDir.absolutePath,
                appGroupDir = groupDir.absolutePath,
                legacyExpoDb = if (olderAppPending) null else expo.importSource()?.absolutePath,
                workerThreads = 2u,
                checkIntegrity = false,
            )
            val core = try {
                Core.open(config)
            } catch (error: CoreException.Storage) {
                if (error.code == StorageCode.CORRUPT) Core.setAsideAndReopen(config) else throw error
            }
            val upgrade = try {
                upgradeFromExpo(context, core, expo, olderAppPending, dataDir)
            } catch (error: Throwable) {
                withContext(NonCancellable) { runCatching { core.shutdown() } }
                runCatching { core.close() }
                throw error
            }
            CoreStore(core, scope, upgrade)
        }

        private suspend fun upgradeFromExpo(context: Context, core: Core, expo: ExpoFiles, olderAppPending: Boolean, dataDir: File): ExpoUpgradeReport {
            val app = context.applicationContext ?: context
            val report = ExpoUpgrades.run(
                olderAppPending = olderAppPending,
                importLegacy = { core.importLegacy() },
                carryBlocking = {
                    val local = SharedExpoBlockingPreferences(app.getSharedPreferences(EXPO_BLOCKING_PREFERENCES, Context.MODE_PRIVATE))
                    ExpoBlockingCarry(core.settings(), local, File(dataDir, ExpoBlockingCarry.RECEIPT)).run()
                },
                carryPictures = {
                    val receipt = File(dataDir, ExpoPictureCarry.RECEIPT)
                    val pictureDir = expo.pictureFolder
                    if (!pictureDir.isDirectory || pictureDir.list()?.isEmpty() != false) {
                        0
                    } else {
                        val tabs = core.tabs()
                        val files = tabs.snapshot().open.mapNotNullTo(mutableListOf()) { it.snapshotFile }
                        var cursor: ArchiveCursor? = null
                        do {
                            val page = tabs.archivePage(cursor, "", null, 100u)
                            page.mapNotNullTo(files) { it.snapshotFile }
                            cursor = page.lastOrNull()?.let { ArchiveCursor(it.archivedAtMs ?: 0L, it.id) }
                        } while (page.size == 100)
                        ExpoPictureCarry(pictureDir, File(app.filesDir, TAB_PICTURES), receipt).run(files)
                    }
                },
            )
            Log.i(TAG, "expo upgrade ${describe(report)}")
            return report
        }

        private fun describe(report: ExpoUpgradeReport): String {
            val database = when (val outcome = report.database) {
                is ExpoDatabase.Imported -> with(outcome.counts) { "imported tabs=$tabs archived=$archived states=$states visits=$visits settings=$settings skipped=$skipped" }
                ExpoDatabase.AlreadyImported -> "alreadyImported"
                ExpoDatabase.NoExpoData -> "nothing"
                ExpoDatabase.Unreadable -> "unreadable"
                ExpoDatabase.OlderAppPending -> "olderAppPending"
            }
            return "$database blocking=${report.blockingCarried} pictures=${report.picturesCarried}"
        }

        private const val EXPO_BLOCKING_PREFERENCES = "ardia-blocking"
        private const val TAB_PICTURES = "pictures"
    }
}
