package com.ardia.android.filtering

import android.content.Context
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.ardia.android.core.CoreStore
import com.ardia.blocking.BlockingCategory
import com.ardia.blocking.BlockingSettings
import com.ardia.blocking.ContentBlocker
import com.ardia.blocking.ContentBlockerState
import com.ardia.blocking.FilterLists
import com.ardia.blocking.HttpFilterListDownloader
import com.ardia.browser.DevelopmentWebViewEngine
import com.ardia.browser.PageFilter
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import org.json.JSONArray

data class BlockingOverview(
    val isEnabled: Boolean,
    val blocksAds: Boolean,
    val blocksTrackers: Boolean,
    val hidesCookieBanners: Boolean,
    val trustedSites: List<String>,
    val listCount: Int,
    val ruleCount: Int,
    val isUpdating: Boolean,
    val isOffline: Boolean,
    val lastUpdated: Long?,
    val problem: String?,
)

class AndroidBlocking(context: Context, private val store: CoreStore, private val scope: CoroutineScope) {
    private val app = context.applicationContext
    private val backing = CoreBlockingStore(store, app.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE))
    private val enabledState = MutableStateFlow(enabledIn(store.settingValues.value))

    val settings = BlockingSettings(backing)
    val lists = FilterLists(File(File(app.cacheDir, FOLDER), "Filters"), backing, HttpFilterListDownloader())
    val blocker = ContentBlocker(settings, lists)

    val overview: StateFlow<BlockingOverview> = combine(enabledState, settings.state, lists.state, blocker.state) { _, _, _, _ -> describe() }
        .stateIn(scope, SharingStarted.Eagerly, describe())

    private var attached = false
    private var prepareStarted = false
    private var backgroundStarted = false

    fun attach(engine: DevelopmentWebViewEngine) {
        if (attached) return
        attached = true
        engine.filter = pageFilter(isPrivate = false)
        engine.privateFilter = pageFilter(isPrivate = true)
        follow(store.settingValues.value)
        scope.launch { store.settingValues.collect { follow(it) } }
        scope.launch { combine(enabledState, blocker.scriptletChanges) { _, _ -> }.drop(1).collect { engine.refreshScriptlets() } }
    }

    fun startPreparing() {
        if (prepareStarted) return
        prepareStarted = true
        scope.launch(Dispatchers.Default) { runSafe { blocker.prepare() } }
    }

    fun startBackgroundWork() {
        startPreparing()
        if (backgroundStarted) return
        backgroundStarted = true
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = refreshIfDue()
        })
    }

    fun pageFilter(isPrivate: Boolean): PageFilter = SwitchedPageFilter(blocker.pageFilter(isPrivate)) { enabledState.value }

    fun refreshIfDue() {
        scope.launch(Dispatchers.Default) { runSafe { blocker.refreshIfDue() } }
    }

    suspend fun updateNow() {
        runSafe { blocker.refreshIfDue(force = true) }
    }

    private inline fun runSafe(block: () -> Unit) {
        try {
            block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Throwable) {
        }
    }

    fun applyMyFilters(text: String, finished: (Boolean) -> Unit) {
        scope.launch {
            val applied = runCatching { lists.applyMyFilters(text) }.isSuccess
            finished(applied)
        }
    }

    fun turnOn() = store.setFlag(SettingKey.BLOCKING_ENABLED, true)

    fun setCategory(category: BlockingCategory, on: Boolean) {
        when (category) {
            BlockingCategory.ADS -> settings.blocksAds = on
            BlockingCategory.TRACKERS -> settings.blocksTrackers = on
            BlockingCategory.COOKIE_BANNERS -> settings.hidesCookieBanners = on
        }
    }

    fun blockersEnabled(pageUrl: String?, isPrivate: Boolean): Boolean = enabledState.value && blocker.blockersEnabled(pageUrl, isPrivate)

    fun setBlockersEnabled(pageUrl: String?, enabled: Boolean, isPrivate: Boolean): String? = blocker.setBlockersEnabled(pageUrl, enabled, isPrivate)

    fun blockOnSiteAgain(host: String) = settings.setExempt(host, exempt = false)

    fun endPrivateBrowsing() = settings.endPrivateBrowsing()

    private fun follow(values: Map<SettingKey, SettingValue>) {
        enabledState.value = enabledIn(values)
        flagIn(values, SettingKey.BLOCKING_ADS)?.let { if (it != settings.blocksAds) settings.blocksAds = it }
        flagIn(values, SettingKey.BLOCKING_TRACKERS)?.let { if (it != settings.blocksTrackers) settings.blocksTrackers = it }
        flagIn(values, SettingKey.BLOCKING_COOKIE_BANNERS)?.let { if (it != settings.hidesCookieBanners) settings.hidesCookieBanners = it }
        val wanted = (values[SettingKey.BLOCKING_EXEMPT_HOSTS] as? SettingValue.Text)?.v1?.let(::hostsIn) ?: return
        val held = settings.exemptHosts
        if (wanted == held) return
        (held - wanted).forEach { settings.setExempt(it, exempt = false) }
        (wanted - held).forEach { settings.setExempt(it, exempt = true) }
    }

    private fun describe(): BlockingOverview {
        val chosen = settings.state.value
        val listed = lists.state.value
        val engineState = blocker.state.value
        return BlockingOverview(
            isEnabled = enabledState.value,
            blocksAds = chosen.blocksAds,
            blocksTrackers = chosen.blocksTrackers,
            hidesCookieBanners = chosen.hidesCookieBanners,
            trustedSites = chosen.exemptHosts.sorted(),
            listCount = listed.enabledLists.size,
            ruleCount = listed.enabledRuleCount,
            isUpdating = listed.isUpdating,
            isOffline = listed.isOffline,
            lastUpdated = listed.lastUpdated,
            problem = (engineState as? ContentBlockerState.Failed)?.message ?: listed.buildError,
        )
    }

    private companion object {
        const val PREFERENCES = "ardia-blocking"
        const val FOLDER = "Blocking"

        fun enabledIn(values: Map<SettingKey, SettingValue>): Boolean = flagIn(values, SettingKey.BLOCKING_ENABLED) ?: true

        fun flagIn(values: Map<SettingKey, SettingValue>, key: SettingKey): Boolean? = (values[key] as? SettingValue.Bool)?.v1

        fun hostsIn(text: String): Set<String>? = runCatching {
            val array = JSONArray(text)
            (0 until array.length()).map { array.optString(it).trim() }.filter { it.isNotEmpty() }.toSet()
        }.getOrNull()
    }
}

internal class SwitchedPageFilter(
    private val filter: com.ardia.blocking.PageFilter,
    private val isOn: () -> Boolean,
) : PageFilter {
    override val isReady: Boolean get() = !isOn() || filter.isReady

    override suspend fun awaitReady(timeoutMs: Long): Boolean = if (!isOn()) true else filter.awaitReady(timeoutMs)

    override fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, accept: String?): Boolean =
        isOn() && filter.blocks(requestUrl, pageUrl, isMainFrame, accept)

    override fun scriptsAtDocumentStart(pageUrl: String): List<String> = if (isOn()) filter.scriptsAtDocumentStart(pageUrl) else emptyList()

    override fun scriptsAtDocumentEnd(pageUrl: String): List<String> = if (isOn()) filter.scriptsAtDocumentEnd(pageUrl) else emptyList()

    override fun scriptletsAtDocumentStart(pageUrl: String): String? = if (isOn()) filter.scriptletsAtDocumentStart(pageUrl) else null

    override fun hasScriptlets(pageUrl: String): Boolean = isOn() && filter.hasScriptlets(pageUrl)
}
