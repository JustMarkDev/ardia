package com.ardia.android.reading

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.ardia.browser.ReadableContent
import com.ardia.research.ResearchAnswer
import com.ardia.research.ResearchDigest
import com.ardia.research.ResearchLink
import com.ardia.research.ResearchSearch
import com.ardia.research.ResearchSource
import java.util.UUID
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

interface ResearchWeb {
    suspend fun search(query: String): List<ResearchLink>

    suspend fun read(link: ResearchLink): ReadableContent?

    fun finish()

    fun takeRefusedPrivateAddress(): Boolean
}

class BrowseForMe(
    val query: String,
    val isPrivate: Boolean,
    private val web: ResearchWeb,
    private val model: OnDeviceModel,
    private val cloud: CloudWriter?,
    context: CoroutineContext = Dispatchers.Main.immediate,
) {
    sealed interface Phase {
        data object Searching : Phase
        data class Reading(val done: Int, val total: Int) : Phase
        data object Writing : Phase
        data object Done : Phase
        data class NeedsChatGPT(val note: String?) : Phase
        data class Failed(val message: String) : Phase
    }

    enum class Writer(val outcome: String) {
        ChatGPT("chatgpt"),
        OnDevice("on_device"),
        Excerpts("excerpts"),
    }

    val id: String = UUID.randomUUID().toString()
    var phase: Phase by mutableStateOf<Phase>(Phase.Searching)
        private set
    var links: List<ResearchLink> by mutableStateOf<List<ResearchLink>>(emptyList())
        private set
    var sources: List<ResearchSource> by mutableStateOf<List<ResearchSource>>(emptyList())
        private set
    var answer: String by mutableStateOf("")
        private set
    var writer: Writer? by mutableStateOf<Writer?>(null)
        private set
    var note: String? by mutableStateOf<String?>(null)
        private set
    var cloudConnected: Boolean by mutableStateOf(cloud?.isConnected?.value == true)
        private set
    var cloudAllowed: Boolean by mutableStateOf(!isPrivate)
        private set
    var stoppedEarly: Boolean by mutableStateOf(false)
        private set
    var chatGPTFellBack: Boolean = false
        private set
    var modelMissing: String? = null
        private set
    var refusedPrivateAddress: Boolean = false
        private set
    var onSettled: ((BrowseForMe) -> Unit)? = null

    private val scope = CoroutineScope(SupervisorJob() + context)
    private var task: Job? = null
    private var settledOnce = false
    private var writesWithCloud = false

    val isFinished: Boolean get() = phase is Phase.Done || phase is Phase.NeedsChatGPT || phase is Phase.Failed

    val usesCloud: Boolean get() = cloudAllowed && cloudConnected

    val canUseChatGPTOnPrivate: Boolean get() = isPrivate && !cloudAllowed && cloudConnected && sources.isNotEmpty() && isFinished

    val outcome: String
        get() = when (phase) {
            is Phase.Failed -> "failed"
            is Phase.NeedsChatGPT -> "needs_chatgpt"
            else -> if (stoppedEarly) "stopped" else writer?.outcome ?: "failed"
        }

    fun start() {
        if (task != null) return
        if (!usesCloud) scope.launch { runCatching { model.warmUp() } }
        task = scope.launch { research() }
    }

    fun retry() {
        task?.cancel()
        task = null
        settledOnce = false
        phase = Phase.Searching
        links = emptyList()
        sources = emptyList()
        clearAnswer()
        start()
    }

    fun rewrite() {
        if (sources.isEmpty() || (!isFinished && phase != Phase.Writing)) return retry()
        task?.cancel()
        refusedPrivateAddress = false
        clearAnswer()
        phase = Phase.Writing
        task = scope.launch {
            write()
            finish()
            settle(includeRefusals = !settledOnce)
        }
    }

    fun useChatGPTOnPrivate() {
        if (!canUseChatGPTOnPrivate) return
        cloudAllowed = true
        rewrite()
    }

    fun cloudConnectivityChanged(connected: Boolean) {
        cloudConnected = connected
        if (!connected && writesWithCloud) rewrite()
    }

    fun stopEarly() {
        if (phase != Phase.Writing) return
        task?.cancel()
        task = null
        writesWithCloud = false
        web.finish()
        stoppedEarly = true
        phase = Phase.Done
        settle(includeRefusals = !settledOnce)
    }

    fun cancel() {
        onSettled = null
        task?.cancel()
        task = null
        scope.cancel()
        web.finish()
    }

    fun source(number: Int): ResearchSource? = sources.firstOrNull { it.id == number }

    fun shareText(): String {
        val body = ResearchAnswer.blocks(answer).mapNotNull { block ->
            val line = when (block) {
                is ResearchAnswer.Block.Bullet -> "• ${block.text}"
                else -> block.text
            }.trim()
            line.takeIf { it.isNotEmpty() }
        }.joinToString("\n")
        val cited = ResearchAnswer.citations(answer).mapNotNull(::source)
        val list = cited.joinToString("\n") { "[${it.id}] ${it.url}" }
        return listOf(query, body, list).filter { it.isNotBlank() }.joinToString("\n\n")
    }

    private fun clearAnswer() {
        answer = ""
        writer = null
        note = null
        chatGPTFellBack = false
        stoppedEarly = false
        modelMissing = null
    }

    private suspend fun research() {
        try {
            links = web.search(query)
            if (links.isEmpty()) {
                web.finish()
                phase = Phase.Failed(NO_PAGES)
                return settle()
            }
            sources = readSources(links)
            web.finish()
            if (sources.isEmpty()) {
                phase = Phase.Failed(NOTHING_READABLE)
                return settle()
            }
            phase = Phase.Writing
            write()
            finish()
            settle()
        } catch (cancelled: CancellationException) {
            web.finish()
            throw cancelled
        } catch (error: Exception) {
            web.finish()
            phase = Phase.Failed(UNREACHABLE)
            settle()
        }
    }

    private suspend fun readSources(links: List<ResearchLink>): List<ResearchSource> {
        val wanted = minOf(ResearchSearch.RESULT_LIMIT, links.size)
        phase = Phase.Reading(0, wanted)
        val pages = HashMap<Int, ReadableContent>()
        val permits = Semaphore(READ_CONCURRENCY)
        coroutineScope {
            links.mapIndexed { index, link ->
                async {
                    permits.withPermit {
                        if (pages.size >= wanted) return@withPermit
                        val content = web.read(link)
                        if (content != null && isReadable(content) && pages.size < wanted) pages[index] = content
                        phase = Phase.Reading(minOf(pages.size, wanted), wanted)
                    }
                }
            }.awaitAll()
        }
        val made = mutableListOf<ResearchSource>()
        links.forEachIndexed { index, link ->
            val page = pages[index] ?: return@forEachIndexed
            made += ResearchSource(
                id = made.size + 1,
                url = link.url,
                title = page.title.ifEmpty { link.title },
                siteName = page.siteName.ifEmpty { link.host },
                paragraphs = page.paragraphs,
            )
        }
        return made
    }

    private fun isReadable(content: ReadableContent): Boolean = content.paragraphs.sumOf { it.length } >= ResearchDigest.MINIMUM_SOURCE_CHARACTERS

    private suspend fun write() {
        var problem: String? = null
        val connected = cloud
        if (connected != null && usesCloud && connected.isConnected.value) {
            writesWithCloud = true
            try {
                val prompt = ResearchDigest.prompt(query, sources, CLOUD_CHARACTER_BUDGET)
                connected.stream(ResearchDigest.INSTRUCTIONS, prompt) {
                    if (stoppedEarly) return@stream
                    if (it.isNotBlank()) writer = Writer.ChatGPT
                    answer = it
                }
                if (stoppedEarly) return
                if (answer.isNotBlank()) {
                    writer = Writer.ChatGPT
                    return
                }
                problem = CLOUD_EMPTY
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                currentCoroutineContext().ensureActive()
                if (stoppedEarly) return
                problem = (error as? CloudFailure)?.message ?: CLOUD_FAILED
            } finally {
                writesWithCloud = false
            }
            answer = ""
            writer = null
            chatGPTFellBack = true
        }
        val readiness = model.readiness()
        if (readiness is ModelReadiness.Missing) {
            modelMissing = readiness.telemetry
            return unanswered(problem, readiness)
        }
        val budget = model.characterBudget()
        var failure: Exception? = null
        for (share in listOf(budget, budget / 2)) {
            try {
                val prompt = model.fit(ResearchDigest.INSTRUCTIONS, share) { ResearchDigest.prompt(query, sources, it) }
                model.stream(ResearchDigest.INSTRUCTIONS, prompt) {
                    if (stoppedEarly) return@stream
                    if (it.isNotBlank()) writer = Writer.OnDevice
                    answer = it
                }
                if (stoppedEarly) return
                if (answer.isNotBlank()) {
                    writer = Writer.OnDevice
                    if (problem != null) note = "$problem ${model.name} answered on this phone instead."
                    return
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                currentCoroutineContext().ensureActive()
                if (stoppedEarly) return
                failure = error
            }
            answer = ""
            writer = null
        }
        val missed = model.writingFailed(failure)
        modelMissing = missed.telemetry
        unanswered(problem, missed)
    }

    private fun unanswered(problem: String?, missing: ModelReadiness.Missing) {
        if (stoppedEarly) return
        val reason = when {
            missing.isDownloading -> "${model.name} is still downloading to this phone."
            !missing.isOffered -> null
            else -> "${missing.reason}."
        }
        val quoted = ResearchExcerpts.answer(query, sources)
        if (quoted.isNotEmpty()) {
            answer = quoted
            writer = Writer.Excerpts
            note = listOfNotNull(problem, reason, EXCERPTS_NOTE).joinToString(" ")
            return
        }
        phase = when {
            usesCloud -> Phase.Failed(problem ?: listOfNotNull(reason, TRY_AGAIN).joinToString(" "))
            missing.isMomentary -> Phase.Failed(listOfNotNull(problem, reason, TRY_AGAIN).joinToString(" "))
            else -> Phase.NeedsChatGPT(listOfNotNull(problem, reason).joinToString(" ").ifEmpty { null })
        }
    }

    private fun finish() {
        if (phase == Phase.Writing) phase = Phase.Done
    }

    private fun settle(includeRefusals: Boolean = true) {
        if (!isFinished) return
        settledOnce = true
        refusedPrivateAddress = if (includeRefusals) web.takeRefusedPrivateAddress() else false
        onSettled?.invoke(this)
    }

    companion object {
        const val READ_CONCURRENCY = 3
        const val CLOUD_CHARACTER_BUDGET = 24_000
        const val NO_PAGES = "Couldn’t find pages for this search."
        const val NOTHING_READABLE = "Couldn’t read any of the pages for this search."
        const val UNREACHABLE = "Couldn’t reach the web. Check your connection and try again."
        const val CLOUD_EMPTY = "ChatGPT didn’t answer."
        const val CLOUD_FAILED = "ChatGPT couldn’t answer."
        const val EXCERPTS_NOTE = "Here are the closest lines from each page."
        const val TRY_AGAIN = "Try again."
    }
}
