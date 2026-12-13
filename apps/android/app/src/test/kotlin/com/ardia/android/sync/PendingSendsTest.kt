package com.ardia.android.sync

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PendingSendsTest {
    @Test
    fun readsSendsTheExpoAppLeftPending() {
        val stored = """[{"key":"k1","url":"https://example.com","title":"Example","deviceId":"mac-1","at":5,"window":7,"spaceId":"space-1"},""" +
            """{"key":"k2","url":"https://example.org","title":"","deviceId":"mac-2","at":6},{"key":"","url":"https://x","deviceId":"d"}]"""
        val items = PendingSends.decode(stored)
        assertEquals(
            listOf(
                PendingSend("k1", "https://example.com", "Example", "mac-1", 5, 7, "space-1"),
                PendingSend("k2", "https://example.org", "", "mac-2", 6, null, null),
            ),
            items,
        )
        assertEquals(items, PendingSends.decode(PendingSends.encode(items)))
    }

    @Test
    fun unreadableQueuesAreEmpty() {
        assertEquals(emptyList<PendingSend>(), PendingSends.decode("not json"))
        assertEquals(emptyList<PendingSend>(), PendingSends.decode(null))
    }

    @Test
    fun waitsForSyncToKnowTheDevice() {
        assertEquals(SendWait.Next.Send, SendWait.next(isEnabled = true, canSend = true, settled = false, deviceKnown = true))
        assertEquals(SendWait.Next.Wait, SendWait.next(isEnabled = true, canSend = false, settled = false, deviceKnown = true))
        assertEquals(SendWait.Next.Wait, SendWait.next(isEnabled = true, canSend = true, settled = false, deviceKnown = false))
        assertEquals(SendWait.Next.GiveUp, SendWait.next(isEnabled = true, canSend = true, settled = true, deviceKnown = false))
        assertEquals(SendWait.Next.GiveUp, SendWait.next(isEnabled = false, canSend = false, settled = false, deviceKnown = false))
    }

    @Test
    fun resumesOnlySendsTheShareSheetGaveUpOnAndDropsThemAfterADay() {
        val item = PendingSend("k", "https://example.com", "", "mac", at = 1_000, window = null)
        assertFalse(SendWait.resumable(item, 1_000 + PendingSends.WAIT_MILLIS - 1))
        assertTrue(SendWait.resumable(item, 1_000 + PendingSends.WAIT_MILLIS))
        assertFalse(SendWait.expired(item, 1_000 + PendingSends.MAXIMUM_AGE_MILLIS))
        assertTrue(SendWait.expired(item, 1_000 + PendingSends.MAXIMUM_AGE_MILLIS + 1))
    }

    @Test
    fun settlesOnlyAfterAQuietSuccessfulCycle() {
        assertTrue(SendWait.settled(SyncState(health = SyncHealth.Ok(1))))
        assertFalse(SendWait.settled(SyncState(health = SyncHealth.Ok(1), cycling = true)))
        assertFalse(SendWait.settled(SyncState(health = SyncHealth.Connecting)))
    }

    @Test
    fun retriesYoungSendsOnceTheyAgeAndFailedOnesWhileHealthy() {
        val young = PendingSend("young", "https://example.com", "", "mac", at = 10_000, window = null)
        val old = PendingSend("old", "https://example.org", "", "mac", at = 0, window = null)
        val now = 15_000L
        assertEquals(10_000 + PendingSends.WAIT_MILLIS, SendWait.nextAttemptAt(listOf(young), now))
        assertEquals(now + PendingSends.RETRY_MILLIS, SendWait.nextAttemptAt(listOf(old.copy(at = -PendingSends.WAIT_MILLIS)), now))
        assertEquals(10_000 + PendingSends.WAIT_MILLIS, SendWait.nextAttemptAt(listOf(old.copy(at = -PendingSends.WAIT_MILLIS), young), now))
        assertEquals(null, SendWait.nextAttemptAt(emptyList(), now))
        assertEquals(null, SendWait.nextAttemptAt(listOf(old.copy(at = now - PendingSends.MAXIMUM_AGE_MILLIS - 1)), now))
    }

    @Test
    fun keepsAnExplicitSpaceAndFallsBackOnlyForSendsWithoutOne() {
        val spaces = listOf("work", "home")
        assertEquals(listOf("home"), SendWait.candidateSpaces("home", "work", spaces, settled = false))
        assertEquals(listOf("home"), SendWait.candidateSpaces("home", "work", spaces, settled = true))
        assertEquals(emptyList<String>(), SendWait.candidateSpaces("gone", "work", spaces, settled = true))
        assertEquals(emptyList<String>(), SendWait.candidateSpaces(null, "work", spaces, settled = false))
        assertEquals(listOf("home", "work"), SendWait.candidateSpaces(null, "home", spaces, settled = true))
    }
}
