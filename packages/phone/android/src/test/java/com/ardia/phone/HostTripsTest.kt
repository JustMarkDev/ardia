package com.ardia.phone

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HostTripsTest {
    @Test
    fun onlyALaunchThatAsksForAResultWaits() {
        try {
            HostTrips.forRequest(-1) { assertFalse("startActivity passes -1: another app opened, Ardia is left", HostTrips.awaitingResult) }
            assertFalse(HostTrips.awaitingResult)
            HostTrips.forRequest(0) { assertTrue(HostTrips.awaitingResult) }
            assertTrue(HostTrips.awaitingResult)
            HostTrips.returned()
            HostTrips.forRequest(47_201) { assertTrue(HostTrips.awaitingResult) }
        } finally {
            HostTrips.returned()
        }
    }

    @Test
    fun aLaunchThatFailsLeavesNothingWaiting() {
        try {
            HostTrips.forResult { throw IllegalStateException("no activity") }
        } catch (expected: IllegalStateException) {
            assertFalse(HostTrips.awaitingResult)
        }
        assertFalse(HostTrips.awaitingResult)
    }
}
