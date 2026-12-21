package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WebViewLifecyclePauseTest {
    @Test
    fun pausesAndResumesLiveViewsAndTimersOncePerTransition() {
        val views = mutableListOf("a", "b")
        val events = mutableListOf<String>()
        val lifecycle = WebViewLifecyclePause(
            live = { views.toList() },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers:$it" },
            resumeTimers = { events += "resumeTimers:$it" },
        )

        lifecycle.leaveFront()
        lifecycle.leaveFront()
        assertEquals(listOf("pause:a", "pause:b", "pauseTimers:a"), events)

        events.clear()
        lifecycle.enterFront()
        lifecycle.enterFront()
        assertEquals(listOf("resumeTimers:a", "resume:a", "resume:b"), events)
    }

    @Test
    fun resumesTimersOnNextViewWhenAllViewsClosedWhilePaused() {
        val views = mutableListOf("a")
        val events = mutableListOf<String>()
        val lifecycle = WebViewLifecyclePause(
            live = { views.toList() },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers:$it" },
            resumeTimers = { events += "resumeTimers:$it" },
        )

        lifecycle.leaveFront()
        views.clear()
        lifecycle.enterFront()
        events.clear()

        lifecycle.viewReady("c")
        assertEquals(listOf("resumeTimers:c"), events)
    }

    @Test
    fun pausesAViewCreatedWhileInBackground() {
        val views = mutableListOf<String>()
        val events = mutableListOf<String>()
        val lifecycle = WebViewLifecyclePause(
            live = { views.toList() },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers:$it" },
            resumeTimers = { events += "resumeTimers:$it" },
        )

        lifecycle.leaveFront()
        assertEquals(emptyList<String>(), events)

        views += "a"
        lifecycle.viewReady("a")
        assertEquals(listOf("pause:a", "pauseTimers:a"), events)

        events.clear()
        lifecycle.enterFront()
        assertEquals(listOf("resumeTimers:a", "resume:a"), events)
    }

    @Test
    fun resumesTimersBeforeLastLiveViewIsDestroyedWhilePaused() {
        val views = mutableListOf("a", "b")
        val events = mutableListOf<String>()
        val lifecycle = WebViewLifecyclePause(
            live = { views.toList() },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers:$it" },
            resumeTimers = { events += "resumeTimers:$it" },
        )

        lifecycle.leaveFront()
        events.clear()

        lifecycle.beforeDestroy("a")
        views.remove("a")
        assertEquals(emptyList<String>(), events)

        lifecycle.beforeDestroy("b")
        views.remove("b")
        assertEquals(listOf("resumeTimers:b"), events)

        events.clear()
        lifecycle.enterFront()
        assertEquals(emptyList<String>(), events)
    }

    @Test
    fun aHoldKeepsTimersRunningWhileAwayAndItsReleasePausesThem() {
        val views = mutableListOf("a")
        val events = mutableListOf<String>()
        var held = true
        val lifecycle = WebViewLifecyclePause(
            live = { views.toList() },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers:$it" },
            resumeTimers = { events += "resumeTimers:$it" },
            timersHeld = { held },
        )

        lifecycle.leaveFront()
        assertEquals("sound playing when the app leaves keeps the timers its page feeds it with", listOf("pause:a"), events)

        events.clear()
        held = false
        lifecycle.holdsChanged()
        assertEquals(listOf("pauseTimers:a"), events)

        events.clear()
        held = true
        lifecycle.holdsChanged()
        lifecycle.holdsChanged()
        assertEquals(listOf("resumeTimers:a"), events)

        events.clear()
        lifecycle.enterFront()
        held = false
        lifecycle.holdsChanged()
        assertEquals("back in front nothing pauses the timers, whatever the holds do", listOf("resume:a"), events)
    }

    @Test
    fun aSoundOnlyHoldSchedulesRecheckUntilSoundEndsOrAppReturnsOrLastViewCloses() {
        val views = mutableListOf("a")
        val events = mutableListOf<String>()
        val rechecks = mutableListOf<Boolean>()
        var soundHeld = true
        var otherHeld = false
        val lifecycle = WebViewLifecyclePause(
            live = { views.toList() },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers:$it" },
            resumeTimers = { events += "resumeTimers:$it" },
            timersHeld = { otherHeld || soundHeld },
            heldBySoundOnly = { !otherHeld && soundHeld },
            scheduleRecheck = { rechecks += it },
        )

        lifecycle.leaveFront()
        assertEquals(listOf("pause:a"), events)
        assertEquals(listOf(true), rechecks)
        assertTrue(lifecycle.needsRecheck)

        soundHeld = false
        lifecycle.holdsChanged()
        assertEquals(listOf("pause:a", "pauseTimers:a"), events)
        assertEquals(listOf(true, false), rechecks)
        assertFalse(lifecycle.needsRecheck)

        soundHeld = true
        otherHeld = true
        lifecycle.holdsChanged()
        assertEquals(listOf("pause:a", "pauseTimers:a", "resumeTimers:a"), events)
        assertEquals(listOf(true, false), rechecks)
        assertFalse(lifecycle.needsRecheck)

        otherHeld = false
        lifecycle.holdsChanged()
        assertEquals(listOf(true, false, true), rechecks)
        assertTrue(lifecycle.needsRecheck)

        lifecycle.enterFront()
        assertEquals(listOf(true, false, true, false), rechecks)
        assertFalse(lifecycle.needsRecheck)

        lifecycle.leaveFront()
        assertEquals(listOf(true, false, true, false, true), rechecks)
        assertTrue(lifecycle.needsRecheck)

        lifecycle.beforeDestroy("a")
        views.remove("a")
        assertEquals(listOf(true, false, true, false, true, false), rechecks)
        assertFalse(lifecycle.needsRecheck)
    }
}
