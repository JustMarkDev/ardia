package com.ardia.android.reading

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.ardia.browser.ReadableContent
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class PageReader(
    val pageId: String,
    val document: Long,
    val isPrivate: Boolean,
    title: String,
    val url: String,
    private val read: suspend () -> ReadableContent,
    private val isCurrent: () -> Boolean,
    context: CoroutineContext = Dispatchers.Main.immediate,
) {
    sealed interface Phase {
        data object Reading : Phase
        data class Ready(val content: ReadableContent) : Phase
        data class Failed(val message: String) : Phase
    }

    var title: String by mutableStateOf(title)
        private set
    var phase: Phase by mutableStateOf<Phase>(Phase.Reading)
        private set
    var onSettled: ((PageReader) -> Unit)? = null

    private val scope = CoroutineScope(SupervisorJob() + context)
    private var task: Job? = null

    val outcome: String get() = if (phase is Phase.Ready) "shown" else "failed"

    fun start() {
        if (task != null) return
        task = scope.launch { run() }
    }

    fun retry() {
        task?.cancel()
        task = null
        phase = Phase.Reading
        start()
    }

    fun cancel() {
        onSettled = null
        task?.cancel()
        task = null
        scope.cancel()
    }

    private suspend fun run() {
        val content = try {
            read()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            null
        }
        if (!isCurrent()) return
        phase = when {
            content == null -> Phase.Failed(COULD_NOT_READ)
            !isReadable(content) -> Phase.Failed(NOT_AN_ARTICLE)
            else -> {
                if (content.title.isNotEmpty()) title = content.title
                Phase.Ready(content)
            }
        }
        onSettled?.invoke(this)
    }

    companion object {
        const val MINIMUM_CHARACTERS = 200
        const val COULD_NOT_READ = "Couldn’t read this page."
        const val NOT_AN_ARTICLE = "This page doesn’t have enough text to show in Reader."

        fun isReadable(content: ReadableContent): Boolean = content.paragraphs.sumOf { it.length } >= MINIMUM_CHARACTERS
    }
}
