package com.ardia.android.browse

import kotlinx.coroutines.withTimeoutOrNull

internal class ExitClear(
    private val enabled: () -> Boolean,
    private val pending: () -> Boolean,
    private val mark: (Boolean) -> Unit,
    private val clear: suspend () -> Boolean,
) {
    private var visits = 0

    fun becameActive() {
        visits += 1
        if (enabled()) markAs(true)
    }

    suspend fun left() {
        if (!enabled()) return
        markAs(true)
        val visit = visits
        if (clear() && visit == visits) markAs(false)
    }

    suspend fun launched() {
        if (enabled() && pending() && withTimeoutOrNull(LONGEST_LAUNCH_MILLIS) { clear() } == true) markAs(false)
    }

    fun changed(on: Boolean) = markAs(on)

    private fun markAs(next: Boolean) {
        if (pending() != next) mark(next)
    }

    companion object {
        const val LONGEST_LAUNCH_MILLIS = 5_000L
    }
}
