package com.ardia.talk

import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

class TalkToMeVoice(
    private val store: File,
    private val download: () -> TalkVoiceDownload,
    private val seams: Seams,
    private val downloadBytes: Long = TalkVoicePack.BYTES,
    private val files: List<TalkVoiceFolder.Pinned> = TalkVoiceFolder.FILES,
    private val scratch: File? = null,
) {
    interface Seams {
        fun work(task: () -> Unit)
        fun main(task: () -> Unit)
        fun now(): Long
        fun count(name: String) {}
        fun log(line: String) {}
    }

    sealed interface State {
        data object Checking : State
        data class Absent(val bytes: Long) : State
        data class Downloading(val fraction: Double) : State
        data class Ready(val bytes: Long) : State
        data class Failed(val message: String) : State
    }

    var state: State = State.Checking
        private set(value) {
            if (field == value) return
            field = value
            listeners.forEach { it(value) }
        }

    val isReady: Boolean get() = state is State.Ready

    private val listeners = mutableListOf<(State) -> Unit>()
    private var running: AtomicBoolean? = null
    private var checks = 0

    fun listen(listener: (State) -> Unit) {
        listeners += listener
    }

    fun refresh() {
        if (running != null || state is State.Failed) return
        val check = ++checks
        seams.work {
            scratch?.let { TalkVoiceDownload.reclaimArchives(it) }
            val staged = runCatching { TalkVoiceFolder.reclaim(store, files) }.getOrNull()
            seams.main {
                if (check != checks || running != null || state is State.Failed) return@main
                state = if (staged != null) State.Ready(files.sumOf { it.bytes }) else State.Absent(downloadBytes)
            }
        }
    }

    fun start() {
        if (running != null) return
        val cancelled = AtomicBoolean(false)
        running = cancelled
        checks++
        state = State.Downloading(0.0)
        val started = seams.now()
        seams.work {
            val result = runCatching {
                download().fetch(isCancelled = { cancelled.get() }) { fraction -> seams.main { if (running === cancelled && !cancelled.get()) state = State.Downloading(fraction) } }.close()
            }
            seams.main { finished(cancelled, result, started) }
        }
    }

    private fun finished(cancelled: AtomicBoolean, result: Result<Unit>, started: Long) {
        if (running !== cancelled) return
        running = null
        if (cancelled.get()) return
        result.onSuccess {
            seams.log("TALKTOME voice installed after ${seams.now() - started} ms")
            seams.count("voice_downloads")
            state = State.Ready(files.sumOf { it.bytes })
        }
        result.onFailure { failure ->
            if (failure is CancellationException) return
            seams.log("TALKTOME download failed: ${failure.message ?: failure.javaClass.simpleName}")
            seams.count("download_failed")
            state = State.Failed(problem(failure))
        }
    }

    fun cancel() {
        running?.set(true)
        running = null
        state = State.Absent(downloadBytes)
    }

    fun remove() {
        cancel()
        checks++
        seams.work {
            scratch?.let { TalkVoiceDownload.reclaimArchives(it) }
            runCatching { TalkVoiceFolder.remove(store) }
        }
    }

    fun clearFailure() {
        if (state is State.Failed) state = State.Absent(downloadBytes)
    }

    companion object {
        const val CHECK_CONNECTION = "Couldn’t download the voice. Check your connection and try again."
        const val TRY_LATER = "Couldn’t download the voice. Try again in a moment."

        fun problem(failure: Throwable): String = if (failure is TalkVoiceDownload.Problem.Offline) CHECK_CONNECTION else TRY_LATER
    }
}
