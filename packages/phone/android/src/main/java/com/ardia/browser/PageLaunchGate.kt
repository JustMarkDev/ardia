package com.ardia.browser

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class PageLaunchGate(
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
) {
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private var waitJob: Job? = null
    private var waiting = false
    private var generation = 0L

    val isWaiting: Boolean get() = waiting

    fun begin(
        filter: PageFilter?,
        timeoutMs: Long = PageFilter.DEFAULT_READY_TIMEOUT_MS,
        onProceed: () -> Unit,
    ) {
        if (filter == null || filter.isReady) {
            cancel()
            onProceed()
            return
        }
        cancel()
        val token = ++generation
        waiting = true
        waitJob = scope.launch {
            filter.awaitReady(timeoutMs)
            if (!isActive || generation != token) return@launch
            waiting = false
            waitJob = null
            onProceed()
        }
    }

    fun cancel() {
        generation += 1
        waitJob?.cancel()
        waitJob = null
        waiting = false
    }

    fun close() {
        cancel()
        scope.cancel()
    }
}
