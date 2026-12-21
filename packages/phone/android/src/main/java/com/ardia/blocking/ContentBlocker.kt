package com.ardia.blocking

import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

sealed class ContentBlockerState {
    data object Preparing : ContentBlockerState()

    data class Ready(val updatedAt: Long?) : ContentBlockerState()

    data class Failed(val message: String) : ContentBlockerState()
}

class ContentBlocker(
    val settings: BlockingSettings,
    val filterLists: FilterLists,
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Default),
    private val workDispatcher: CoroutineDispatcher = BlockingWorker.dispatcher,
    private val onEngineInstalled: (() -> Unit)? = null,
    private val onRegexRulesOverBudget: ((Int) -> Unit)? = null,
    private val onEngineBuildFailed: (() -> Unit)? = null,
    private val engineBuilder: (List<EngineSource>) -> FilterEngine = FilterEngine::build,
) {
    private val seeds = SeedRules.sources()
    private val mutableState = MutableStateFlow<ContentBlockerState>(ContentBlockerState.Preparing)
    private val prepareLock = Mutex()
    private val installLock = Mutex()
    private val readySignal = CompletableDeferred<Unit>()
    private var prepared = false
    private var installedRevision = -1L
    private val engineRevision = MutableStateFlow(0L)

    @Volatile
    var engine: FilterEngine = FilterEngine.build(seeds)
        private set

    val state: StateFlow<ContentBlockerState> = mutableState.asStateFlow()

    val isReady: Boolean get() = readySignal.isCompleted

    val scriptletChanges: Flow<Unit> = combine(settings.revision, engineRevision) { _, _ -> }

    val isRefreshing: Boolean get() = filterLists.state.value.isUpdating

    val regexRulesSkippedForBudget: Long get() = ListRegex.rulesSkippedForBudget

    fun start(): Job = scope.launch { prepare() }

    suspend fun awaitReady(timeoutMs: Long = DEFAULT_READY_TIMEOUT_MS): Boolean {
        if (readySignal.isCompleted) return true
        if (timeoutMs <= 0L) return false
        return withTimeoutOrNull(timeoutMs) {
            readySignal.await()
            true
        } ?: false
    }

    suspend fun prepare() {
        prepareLock.withLock {
            if (prepared) {
                readySignal.complete(Unit)
                return
            }
            try {
                val directory = filterLists.directory
                val ready = try {
                    withContext(Dispatchers.IO) { directory.isDirectory || directory.mkdirs() }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Throwable) {
                    false
                }
                if (!ready) {
                    mutableState.value = ContentBlockerState.Failed("Ardia couldn’t set up content blocking. Restart Ardia to try again.")
                    return
                }
                scope.launch(workDispatcher) { runCatching { PublicSuffixes.shared } }
                val loaded = try {
                    filterLists.loadCompiled()
                    true
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Throwable) {
                    mutableState.value = ContentBlockerState.Failed(FilterLists.ENGINE_BUILD_ERROR)
                    runCatching { onEngineBuildFailed?.invoke() }
                    false
                }
                if (loaded) syncEngine()
                prepared = true
                scope.launch { filterLists.compiled.filterNotNull().collect { install(it) } }
                if (loaded && mutableState.value !is ContentBlockerState.Failed) {
                    mutableState.value = if (filterLists.hasUnrecoveredBuildFailure) {
                        ContentBlockerState.Failed(FilterLists.ENGINE_BUILD_ERROR)
                    } else {
                        ContentBlockerState.Ready(filterLists.state.value.lastUpdated)
                    }
                }
            } finally {
                if (prepared || mutableState.value !is ContentBlockerState.Preparing) {
                    readySignal.complete(Unit)
                }
            }
        }
    }

    suspend fun refreshIfDue(now: Long = System.currentTimeMillis(), force: Boolean = false) {
        prepare()
        if (force) filterLists.updateNow() else filterLists.updateIfNeeded(now)
        syncEngine()
        if (mutableState.value is ContentBlockerState.Ready) mutableState.value = ContentBlockerState.Ready(filterLists.state.value.lastUpdated)
    }

    fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean): Boolean =
        blocks(requestUrl, pageUrl, isMainFrame, type = null, isPrivate = false)

    fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, type: RequestType?, isPrivate: Boolean, accept: String? = null): Boolean {
        val context = RequestContext.current()
        if (!context.loadRequest(requestUrl)) return false
        context.loadPage(pageUrl, isMainFrame)
        val snapshot = settings.snapshot
        if (context.pageKnown && snapshot.isExempt(context.pageSuffixHashes, context.pageSuffixCount, isPrivate)) return false
        context.categoryMask = snapshot.categoryMask
        context.type = type ?: context.inferType(isMainFrame, accept)
        return engine.blocks(context)
    }

    fun scriptsAtDocumentStart(pageUrl: String): List<String> = scriptsAtDocumentStart(pageUrl, isPrivate = false)

    fun scriptsAtDocumentStart(pageUrl: String, isPrivate: Boolean): List<String> {
        val context = pageContext(pageUrl, isPrivate) ?: return emptyList()
        val css = engine.hidingCss(context) ?: return emptyList()
        val scripts = ArrayList<String>(2)
        if (css.generic.isNotEmpty()) scripts += BlockingScripts.hiding(css.generic)
        if (css.specific.isNotEmpty()) scripts += BlockingScripts.hiding(css.specific)
        return scripts
    }

    fun scriptsAtDocumentEnd(pageUrl: String): List<String> = scriptsAtDocumentEnd(pageUrl, isPrivate = false)

    fun scriptsAtDocumentEnd(pageUrl: String, isPrivate: Boolean): List<String> {
        if (!settings.hidesCookieBanners) return emptyList()
        pageContext(pageUrl, isPrivate) ?: return emptyList()
        return listOf(BlockingScripts.consent)
    }

    fun scriptletsAtDocumentStart(pageUrl: String, isPrivate: Boolean): String? {
        val host = hostOf(pageUrl)
        if (host != null && settings.isExempt(host, isPrivate)) return null
        return engine.scriptlets(settings.snapshot.categoryMask).script
    }

    fun hasScriptlets(pageUrl: String, isPrivate: Boolean): Boolean {
        val host = hostOf(pageUrl) ?: return false
        if (settings.isExempt(host, isPrivate)) return false
        return engine.scriptlets(settings.snapshot.categoryMask).table.bodies(host).isNotEmpty()
    }

    fun blockersEnabled(pageUrl: String?, isPrivate: Boolean = false): Boolean = !settings.isExempt(hostOf(pageUrl), isPrivate)

    fun setBlockersEnabled(pageUrl: String?, enabled: Boolean, isPrivate: Boolean = false): String? {
        val host = hostOf(pageUrl) ?: return null
        settings.setExempt(host, !enabled, isPrivate)
        return if (enabled) "Blockers enabled for $host" else "Blockers disabled for $host"
    }

    fun pageFilter(isPrivate: Boolean = false, counter: BlockedResourceCounter? = null): PageFilter = PageFilter(this, isPrivate, counter)

    private fun pageContext(pageUrl: String, isPrivate: Boolean): RequestContext? {
        val host = hostOf(pageUrl) ?: return null
        val context = RequestContext.current()
        context.loadHost(host)
        if (!context.pageKnown) return null
        val snapshot = settings.snapshot
        if (snapshot.isExempt(context.pageSuffixHashes, context.pageSuffixCount, isPrivate)) return null
        context.categoryMask = snapshot.categoryMask
        return context
    }

    private sealed interface BuildResult {
        class Success(val engine: FilterEngine) : BuildResult

        data object Failed : BuildResult
    }

    internal suspend fun syncEngine(): Boolean = filterLists.compiled.value?.let { install(it) } ?: false

    private suspend fun install(compiled: CompiledFilters): Boolean = installLock.withLock {
        val current = filterLists.compiled.value ?: return@withLock false
        val latest = if (current.revision > compiled.revision) current else compiled
        if (latest.revision <= installedRevision) return@withLock true
        val built = withContext(workDispatcher) {
            try {
                BuildResult.Success(engineBuilder(seeds + latest.sources))
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Throwable) {
                BuildResult.Failed
            }
        }
        when (built) {
            is BuildResult.Success -> {
                val next = built.engine
                engine = next
                installedRevision = latest.revision
                engineRevision.value += 1
                mutableState.value = ContentBlockerState.Ready(filterLists.state.value.lastUpdated)
                if (latest.sources.isNotEmpty()) {
                    filterLists.noteEngineInstalled(
                        clearListRetries = latest.sources.any { !it.isOwner },
                        clearOwnerFailure = latest.sources.any { it.isOwner },
                    )
                }
                runCatching { onEngineInstalled?.invoke() }
                val overBudget = next.stats.regexRulesOverBudget
                if (overBudget > 0) runCatching { onRegexRulesOverBudget?.invoke(overBudget) }
                true
            }
            BuildResult.Failed -> {
                mutableState.value = ContentBlockerState.Failed(FilterLists.ENGINE_BUILD_ERROR)
                runCatching { onEngineBuildFailed?.invoke() }
                if (latest.sources.isNotEmpty()) filterLists.discardFailedCache(latest)
                false
            }
        }
    }

    companion object {
        const val DEFAULT_READY_TIMEOUT_MS = 1_000L

        fun create(directory: File, store: BlockingStore, downloader: FilterListDownloader): ContentBlocker {
            val settings = BlockingSettings(store)
            val lists = FilterLists(File(directory, "Filters"), store, downloader)
            return ContentBlocker(settings, lists)
        }

        internal fun hostOf(url: String?): String? {
            if (url == null) return null
            val schemeEnd = url.indexOf("://")
            if (schemeEnd <= 0) return null
            val scheme = url.substring(0, schemeEnd).lowercase()
            if (scheme != "http" && scheme != "https") return null
            val start = schemeEnd + 3
            var end = start
            while (end < url.length && url[end] != '/' && url[end] != '?' && url[end] != '#') end++
            val authority = url.substring(start, end)
            val at = authority.lastIndexOf('@')
            var host = if (at >= 0) authority.substring(at + 1) else authority
            if (!host.startsWith("[")) {
                val colon = host.indexOf(':')
                if (colon >= 0) host = host.substring(0, colon)
            }
            host = host.lowercase().trimEnd('.')
            return host.ifEmpty { null }
        }
    }
}

class PageFilter internal constructor(
    private val blocker: ContentBlocker,
    private val isPrivate: Boolean,
    private val counter: BlockedResourceCounter?,
) {
    val isReady: Boolean get() = blocker.isReady

    suspend fun awaitReady(timeoutMs: Long = ContentBlocker.DEFAULT_READY_TIMEOUT_MS): Boolean =
        blocker.awaitReady(timeoutMs)

    fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, accept: String? = null): Boolean {
        val blocked = blocker.blocks(requestUrl, pageUrl, isMainFrame, type = null, isPrivate = isPrivate, accept = accept)
        if (blocked) counter?.add(1)
        return blocked
    }

    fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, type: RequestType): Boolean {
        val blocked = blocker.blocks(requestUrl, pageUrl, isMainFrame, type = type, isPrivate = isPrivate)
        if (blocked) counter?.add(1)
        return blocked
    }

    fun scriptsAtDocumentStart(pageUrl: String): List<String> = blocker.scriptsAtDocumentStart(pageUrl, isPrivate)

    fun scriptsAtDocumentEnd(pageUrl: String): List<String> = blocker.scriptsAtDocumentEnd(pageUrl, isPrivate)

    fun scriptletsAtDocumentStart(pageUrl: String): String? = blocker.scriptletsAtDocumentStart(pageUrl, isPrivate)

    fun hasScriptlets(pageUrl: String): Boolean = blocker.hasScriptlets(pageUrl, isPrivate)
}
