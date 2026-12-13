package com.ardia.android.core

import android.content.Context
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import com.ardia.mobile.Bookmarks
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreEvent
import com.ardia.mobile.CoreException
import com.ardia.mobile.Downloads
import com.ardia.mobile.History
import com.ardia.mobile.LogLevel
import com.ardia.mobile.Omnibox
import com.ardia.mobile.SearchConfig
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.Settings
import com.ardia.mobile.Space
import com.ardia.mobile.StorageCode
import com.ardia.mobile.TabAction
import com.ardia.mobile.Tabs
import com.ardia.mobile.TabsChange
import com.ardia.mobile.TabsSnapshot
import com.ardia.mobile.coreVersion
import com.ardia.mobile.setLogger
import com.ardia.mobile.kit.LogcatCoreLogger
import java.io.File

class CoreStore private constructor(
    val core: Core,
    private val scope: CoroutineScope,
) {
    val tabs: Tabs = core.tabs()
    val history: History = core.history()
    val bookmarks: Bookmarks = core.bookmarks()
    val downloads: Downloads = core.downloads()
    val settings: Settings = core.settings()
    val omnibox: Omnibox = core.omnibox()
    val version: String = coreVersion()

    private val snapshotState = MutableStateFlow(tabs.snapshot())
    val snapshot: StateFlow<TabsSnapshot> = snapshotState.asStateFlow()

    private val settingState = MutableStateFlow(readSettings())
    val settingValues: StateFlow<Map<SettingKey, SettingValue>> = settingState.asStateFlow()

    private val spaceState = MutableStateFlow(tabs.spaces())
    val spaces: StateFlow<List<Space>> = spaceState.asStateFlow()

    private val historyState = MutableStateFlow(0L)
    val historyRevision: StateFlow<Long> = historyState.asStateFlow()

    private val bookmarkState = MutableStateFlow(0L)
    val bookmarkRevision: StateFlow<Long> = bookmarkState.asStateFlow()

    private val downloadState = MutableStateFlow(0L)
    val downloadRevision: StateFlow<Long> = downloadState.asStateFlow()

    private val problemState = MutableStateFlow<StorageCode?>(null)
    val storageProblem: StateFlow<StorageCode?> = problemState.asStateFlow()

    private var listening: Job? = null

    fun start() {
        configureSearch()
        if (listening != null) return
        listening = scope.launch(Dispatchers.Main, CoroutineStart.UNDISPATCHED) {
            val events = core.events()
            while (true) {
                val event = runCatching { events.next() }.getOrNull() ?: break
                when (event) {
                    is CoreEvent.TabsChanged -> refreshTabs()
                    is CoreEvent.SettingsChanged -> {
                        settingState.value = readSettings()
                        if (event.keys.contains(SettingKey.SEARCH_ENGINE)) configureSearch()
                    }
                    is CoreEvent.HistoryChanged -> historyState.value += 1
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

    fun refreshTabs() {
        val next = tabs.snapshot()
        if (next.revision != snapshotState.value.revision || next != snapshotState.value) snapshotState.value = next
        spaceState.value = tabs.spaces()
    }

    private fun refreshAll() {
        refreshTabs()
        settingState.value = readSettings()
        historyState.value += 1
        bookmarkState.value += 1
        downloadState.value += 1
    }

    fun apply(action: TabAction): TabsChange? = try {
        tabs.apply(action, System.currentTimeMillis()).also { refreshTabs() }
    } catch (error: CoreException) {
        Log.w(TAG, "tabs.apply failed: $error")
        null
    }

    private fun readSettings(): Map<SettingKey, SettingValue> = settings.all().associate { it.key to it.value }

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
            val config = CoreConfig(
                dataDir = dataDir.absolutePath,
                appGroupDir = groupDir.absolutePath,
                legacyExpoDb = null,
                workerThreads = 2u,
                checkIntegrity = false,
            )
            val core = try {
                Core.open(config)
            } catch (error: CoreException.Storage) {
                if (error.code == StorageCode.CORRUPT) Core.setAsideAndReopen(config) else throw error
            }
            CoreStore(core, scope)
        }
    }
}
