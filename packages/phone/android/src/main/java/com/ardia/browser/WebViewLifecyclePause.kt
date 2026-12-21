package com.ardia.browser

internal class WebViewLifecyclePause<W>(
    private val live: () -> List<W>,
    private val pauseView: (W) -> Unit,
    private val resumeView: (W) -> Unit,
    private val pauseTimers: (W) -> Unit,
    private val resumeTimers: (W) -> Unit,
    private val timersHeld: () -> Boolean = { false },
    private val keepsRunning: (W) -> Boolean = { false },
    private val heldBySoundOnly: () -> Boolean = { false },
    private val scheduleRecheck: (Boolean) -> Unit = {},
) {
    private var paused = false
    private var timersPaused = false
    private var recheckScheduled = false
    private val pausedViews = ArrayList<W>()

    val needsRecheck: Boolean get() = recheckScheduled

    fun leaveFront() {
        if (paused) return
        paused = true
        val views = live()
        if (views.isEmpty()) return
        for (view in views) pauseUnlessRunning(view)
        settleTimers(views.first())
    }

    fun keepsRunningChanged() {
        if (!paused) return
        val views = live()
        for (view in views) {
            val running = keepsRunning(view)
            val held = pausedViews.any { it === view }
            if (running && held) {
                pausedViews.removeAll { it === view }
                resumeView(view)
            } else if (!running && !held) {
                pauseView(view)
                pausedViews += view
            }
        }
        views.firstOrNull()?.let(::settleTimers)
    }

    private fun pauseUnlessRunning(view: W) {
        if (keepsRunning(view)) return
        pauseView(view)
        pausedViews += view
    }

    fun enterFront() {
        if (!paused) return
        paused = false
        pausedViews.clear()
        updateRecheck()
        val views = live()
        if (views.isEmpty()) return
        if (timersPaused) {
            resumeTimers(views.first())
            timersPaused = false
        }
        for (view in views) resumeView(view)
    }

    fun holdsChanged() {
        if (!paused) return
        live().firstOrNull()?.let(::settleTimers)
    }

    fun viewReady(view: W) {
        if (paused) {
            pauseUnlessRunning(view)
            settleTimers(view)
        } else if (timersPaused) {
            resumeTimers(view)
            timersPaused = false
        }
    }

    fun beforeDestroy(view: W) {
        pausedViews.removeAll { it === view }
        val last = live().none { it !== view }
        if (last && recheckScheduled) {
            recheckScheduled = false
            scheduleRecheck(false)
        }
        if (!timersPaused) return
        if (last) {
            resumeTimers(view)
            timersPaused = false
        }
    }

    private fun settleTimers(view: W) {
        val held = timersHeld() || live().any(keepsRunning)
        if (!held && !timersPaused) {
            pauseTimers(view)
            timersPaused = true
        } else if (held && timersPaused) {
            resumeTimers(view)
            timersPaused = false
        }
        updateRecheck()
    }

    private fun updateRecheck() {
        val wanted = paused && !timersPaused && live().isNotEmpty() && heldBySoundOnly()
        if (wanted == recheckScheduled) return
        recheckScheduled = wanted
        scheduleRecheck(wanted)
    }

    companion object {
        const val SOUND_RECHECK_MILLIS = 10_000L
    }
}
