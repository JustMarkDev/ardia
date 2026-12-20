package com.ardia.android.reading

import android.app.Activity
import android.content.Context
import com.ardia.android.chatgpt.ChatGPTAccount
import com.ardia.android.chatgpt.ChatGPTCloudWriter
import com.ardia.android.talk.TalkToMeHost
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.browser.PageEngine
import com.ardia.browsing.PageDocument
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class Reading(
    val choices: ReadingChoices,
    private val scope: CoroutineScope,
    private val webFor: (isPrivate: Boolean) -> ResearchWeb,
    private val openSource: (url: String, isPrivate: Boolean) -> Unit,
    val model: OnDeviceModel = GeminiNano,
    val chatGPT: ChatGPTAccount? = null,
) {
    private val summaryState = MutableStateFlow<PageSummary?>(null)
    val summary: StateFlow<PageSummary?> = summaryState.asStateFlow()

    private val readerState = MutableStateFlow<PageReader?>(null)
    val reader: StateFlow<PageReader?> = readerState.asStateFlow()

    private val researchState = MutableStateFlow<BrowseForMe?>(null)
    val research: StateFlow<BrowseForMe?> = researchState.asStateFlow()

    private val cloudState = MutableStateFlow<CloudWriter?>(null)
    val cloud: StateFlow<CloudWriter?> = cloudState.asStateFlow()

    private val talkState = MutableStateFlow<TalkToMeHost?>(null)
    val talk: StateFlow<TalkToMeHost?> = talkState.asStateFlow()

    var report: (name: String, fields: Map<String, Any?>) -> Unit = { _, _ -> }

    init {
        chatGPT?.report = { name, fields -> report(name, fields) }
    }

    private val documents = HashMap<String, PageDocument>()
    private var shownPageId: String? = null
    private var cloudWatch: Job? = null

    val summariesOn: Boolean get() = choices.summariesOn.value

    fun connectCloud(writer: CloudWriter?) {
        cloudWatch?.cancel()
        cloudState.value = writer
        if (writer == null) {
            summaryState.value?.cloudConnectivityChanged(false)
            researchState.value?.cloudConnectivityChanged(false)
            return
        }
        cloudWatch = scope.launch {
            writer.isConnected.collect { connected ->
                summaryState.value?.cloudConnectivityChanged(connected)
                researchState.value?.cloudConnectivityChanged(connected)
            }
        }
    }

    fun document(pageId: String): Long = documents[pageId]?.generation ?: 0L

    fun sawPage(pageId: String, url: String?, isLoading: Boolean) {
        val generation = documents.getOrPut(pageId) { PageDocument() }.saw(url, isLoading)
        summaryState.value?.let { if (it.pageId == pageId && it.document != generation) closeSummary() }
        readerState.value?.let { if (it.pageId == pageId && it.document != generation) closeReader() }
    }

    fun showing(pageId: String?) {
        if (shownPageId == pageId) return
        shownPageId = pageId
        summaryState.value?.let { if (it.pageId != pageId) closeSummary() }
        readerState.value?.let { if (it.pageId != pageId) closeReader() }
    }

    fun mayPinch(page: Page): Boolean {
        if (!summariesOn || readerState.value != null || researchState.value != null) return false
        val open = summaryState.value
        return open == null || open.pageId != page.id || open.document != document(page.id)
    }

    fun summarize(page: Page, trigger: PageSummary.Trigger): Boolean {
        if (!summariesOn) return false
        val state = page.state.value
        if (!BrowserUrl.isWeb(state.url) || state.failure != null || state.isLoading) return false
        val generation = document(page.id)
        summaryState.value?.let { open ->
            if (open.pageId == page.id && open.document == generation && open.phase !is PageSummary.Phase.Failed && open.phase !is PageSummary.Phase.Interrupted) return true
        }
        closeSummary()
        val revision = choices.revision
        var made: PageSummary? = null
        val session = PageSummary(
            trigger = trigger,
            pageId = page.id,
            document = generation,
            isPrivate = page.isPrivate,
            title = state.title,
            url = state.url.orEmpty(),
            choice = choices.writer.value,
            model = model,
            cloud = cloudState.value,
            read = { page.readableContent() },
            isCurrent = { summaryState.value === made && choices.revision == revision && document(page.id) == generation },
        )
        made = session
        session.onSettled = { settled ->
            report(
                "page.summarySettled",
                mapOf(
                    "trigger" to settled.trigger.raw,
                    "outcome" to settled.outcome,
                    "chatGPTFellBack" to settled.chatGPTFellBack,
                    "geminiNanoMissing" to settled.modelMissing,
                    "isPrivate" to settled.isPrivate,
                ),
            )
        }
        summaryState.value = session
        report("page.summaryOpened", mapOf("trigger" to trigger.raw, "isPrivate" to page.isPrivate))
        session.start()
        return true
    }

    fun closeSummary() {
        val open = summaryState.value ?: return
        summaryState.value = null
        open.cancel()
    }

    fun openReader(page: Page): Boolean {
        val state = page.state.value
        if (!BrowserUrl.isWeb(state.url) || state.failure != null) return false
        closeSummary()
        closeReader()
        val generation = document(page.id)
        var made: PageReader? = null
        val session = PageReader(
            pageId = page.id,
            document = generation,
            isPrivate = page.isPrivate,
            title = state.title,
            url = state.url.orEmpty(),
            read = { page.readableContent() },
            isCurrent = { readerState.value === made && document(page.id) == generation },
        )
        made = session
        session.onSettled = { settled -> report("page.readerSettled", mapOf("outcome" to settled.outcome, "isPrivate" to settled.isPrivate)) }
        readerState.value = session
        session.start()
        return true
    }

    fun closeReader() {
        val open = readerState.value ?: return
        readerState.value = null
        open.cancel()
    }

    fun browseForMe(query: String, isPrivate: Boolean): Boolean {
        val trimmed = query.trim()
        if (trimmed.isEmpty()) return false
        closeResearch()
        val session = BrowseForMe(trimmed, isPrivate, webFor(isPrivate), model, cloudState.value)
        session.onSettled = { settled ->
            report(
                "browseForMe.settled",
                mapOf(
                    "outcome" to settled.outcome,
                    "chatGPTFellBack" to settled.chatGPTFellBack,
                    "geminiNanoMissing" to settled.modelMissing,
                    "refusedPrivateAddress" to settled.refusedPrivateAddress,
                    "isPrivate" to settled.isPrivate,
                    "sources" to settled.sources.size,
                ),
            )
        }
        researchState.value = session
        report("browseForMe.opened", mapOf("isPrivate" to isPrivate))
        session.start()
        return true
    }

    fun closeResearch() {
        val open = researchState.value ?: return
        researchState.value = null
        talkState.value?.talk?.close(open.id)
        open.cancel()
    }

    fun offerTalk(host: TalkToMeHost) {
        if (talkState.value == null) talkState.value = host
    }

    fun connectChatGPT(activity: Activity, then: (Boolean) -> Unit = {}): Job? {
        val account = chatGPT ?: return null
        return scope.launch(Dispatchers.Main.immediate) { then(account.signIn(activity)) }
    }

    fun disconnectChatGPT(): Job? {
        val account = chatGPT ?: return null
        return scope.launch(Dispatchers.Main.immediate) { account.disconnect() }
    }

    fun stepReader(larger: Boolean) {
        if (choices.stepReader(larger)) reportReaderLook()
    }

    fun chooseReaderSerif(serif: Boolean) {
        if (choices.chooseReaderSerif(serif)) reportReaderLook()
    }

    fun chooseReaderTheme(theme: ReaderTheme) {
        if (choices.chooseReaderTheme(theme)) reportReaderLook()
    }

    private fun reportReaderLook() {
        val look = choices.readerLook.value
        report("reader.appearance", mapOf("step" to look.step, "serif" to look.serif, "theme" to (look.theme?.raw ?: "system")))
    }

    fun openCited(session: BrowseForMe, url: String) {
        if (!BrowserUrl.isWeb(url)) return
        val isPrivate = session.isPrivate
        report("browseForMe.sourceOpened", mapOf("isPrivate" to isPrivate))
        closeResearch()
        openSource(url, isPrivate)
    }

    fun back(): Boolean {
        if (researchState.value != null) {
            closeResearch()
            return true
        }
        if (readerState.value != null) {
            closeReader()
            return true
        }
        if (summaryState.value != null) {
            closeSummary()
            return true
        }
        return false
    }

    fun pageClosed(pageId: String) {
        documents.remove(pageId)
        summaryState.value?.let { if (it.pageId == pageId) closeSummary() }
        readerState.value?.let { if (it.pageId == pageId) closeReader() }
    }

    fun privateBrowsingEnded() {
        if (summaryState.value?.isPrivate == true) closeSummary()
        if (readerState.value?.isPrivate == true) closeReader()
        if (researchState.value?.isPrivate == true) closeResearch()
    }

    fun turnSummaries(on: Boolean) {
        choices.turnSummaries(on)
        if (!on) closeSummary()
        report("pageSummary.enabled", mapOf("on" to on))
    }

    fun chooseWriter(choice: SummaryWriterChoice) {
        choices.chooseWriter(choice)
        closeSummary()
        report("pageSummary.writer", mapOf("writer" to choice.raw))
    }

    suspend fun modelReadiness(): ModelReadiness = runCatching { model.readiness() }.getOrElse {
        ModelReadiness.Missing("${model.name} didn’t start", "errors", isMomentary = true)
    }

    private var warmedUp = false

    fun warmUp(context: Context) {
        if (warmedUp) return
        warmedUp = true
        chatGPT?.let { account ->
            scope.launch(Dispatchers.Main.immediate) { account.restore() }
        }
        scope.launch(Dispatchers.Main.immediate) {
            val problem = withContext(Dispatchers.IO) { TalkToMeHost.engineProblem() }
            if (problem == null) offerTalk(TalkToMeHost(context) { name, fields -> report(name, fields) })
        }
    }

    companion object {
        fun live(context: Context, engine: PageEngine, scope: CoroutineScope, openSource: (url: String, isPrivate: Boolean) -> Unit): Reading {
            val account = ChatGPTAccount(context)
            val reading = Reading(
                choices = ReadingChoices(context),
                scope = scope,
                webFor = { isPrivate -> InertResearchWeb(context, if (isPrivate) engine.privateFilter ?: engine.filter else engine.filter) },
                openSource = openSource,
                chatGPT = account,
            )
            reading.connectCloud(ChatGPTCloudWriter(account, scope))
            return reading
        }
    }
}
