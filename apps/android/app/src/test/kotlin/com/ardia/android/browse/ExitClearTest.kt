package com.ardia.android.browse

import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ExitClearTest {
    private enum class Step { Visit, Leave, LeaveFails, Killed, TurnOn, TurnOff }

    private class Phone {
        var enabled = false
        var pending = false
        var data = false
        var clears = 0
        var succeeds = true
        var app = start()

        fun start() = ExitClear({ enabled }, { pending }, { pending = it }) {
            clears++
            if (succeeds) data = false
            succeeds
        }

        suspend fun take(step: Step) {
            when (step) {
                Step.Visit -> {
                    app.becameActive()
                    data = true
                }
                Step.Leave -> app.left()
                Step.LeaveFails -> {
                    succeeds = false
                    app.left()
                    succeeds = true
                }
                Step.Killed -> {
                    app = start()
                    app.launched()
                }
                Step.TurnOn -> {
                    enabled = true
                    app.changed(true)
                }
                Step.TurnOff -> {
                    enabled = false
                    app.changed(false)
                }
            }
        }
    }

    @Test
    fun noOrderOfVisitsExitsAndKillsKeepsAnOldSession() = runTest {
        val steps = Step.entries
        var orders = 0
        repeat(steps.size * steps.size * steps.size * steps.size * steps.size) { index ->
            val phone = Phone()
            var rest = index
            val taken = List(5) { steps[rest % steps.size].also { rest /= steps.size } }
            for ((at, step) in taken.withIndex()) {
                val before = phone.clears
                phone.take(step)
                val order = taken.take(at + 1).toString()
                if (phone.enabled && step in setOf(Step.Leave, Step.Killed)) assertFalse(order, phone.data)
                if (!phone.enabled) assertEquals(order, before, phone.clears)
                if (!phone.enabled) assertFalse(order, phone.pending)
                if (phone.enabled && phone.data) assertTrue(order, phone.pending)
            }
            orders++
        }
        assertEquals(7776, orders)
    }

    @Test
    fun aFinishedExitLeavesNothingToDoAtLaunch() = runTest {
        val phone = Phone()
        for (step in listOf(Step.TurnOn, Step.Visit, Step.Leave, Step.Killed)) phone.take(step)
        assertEquals(1, phone.clears)
    }

    @Test
    fun comingBackWhileItClearsKeepsTheNewVisitPending() = runTest {
        var pending = false
        val finished = CompletableDeferred<Boolean>()
        val app = ExitClear({ true }, { pending }, { pending = it }) { finished.await() }
        app.becameActive()
        launch { app.left() }
        runCurrent()
        app.becameActive()
        finished.complete(true)
        runCurrent()
        assertTrue(pending)
    }

    @Test
    fun aStuckClearNeverHoldsTheLaunchAndIsTriedAgain() = runTest {
        var pending = true
        ExitClear({ true }, { pending }, { pending = it }) { awaitCancellation() }.launched()
        assertEquals(ExitClear.LONGEST_LAUNCH_MILLIS, currentTime)
        assertTrue(pending)
    }

    @Test
    fun theLastSessionIsClearedBeforeItsTabsAreShown() {
        val app = File("src/main/kotlin/com/ardia/android/ArdiaRustApp.kt").readText()
        assertTrue(app.indexOf("browser.clearLeftFromLastSession()") in 0 until app.indexOf("browser.start()"))
        val activity = File("src/main/kotlin/com/ardia/android/MainActivity.kt").readText()
        assertEquals(2, Regex("""becameActive\(\)""").findAll(activity).count())
    }
}
