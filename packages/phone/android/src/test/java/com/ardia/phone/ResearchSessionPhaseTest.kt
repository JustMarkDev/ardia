package com.ardia.phone

import com.ardia.chatgpt.ChatGPTFailure
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ResearchSessionPhaseTest {
    @Test
    fun aChatGPTFailureThatSignedOutStaysOutOfTheNeedsChatGPTNote() {
        val expired = ChatGPTFailure.Expired.message
        val notOffered = ResearchSession.unansweredPhase(isConnected = false, problem = expired, missing = OnDeviceWriter.Availability.NotOffered)
        assertEquals(ResearchSession.Phase.NeedsChatGPT(null), notOffered)

        val needsUpdate = ResearchSession.unansweredPhase(isConnected = false, problem = expired, missing = OnDeviceWriter.Availability.NeedsUpdate)
        assertEquals(ResearchSession.Phase.NeedsChatGPT("${OnDeviceWriter.Availability.NeedsUpdate.reason}."), needsUpdate)
        assertFalse((needsUpdate as ResearchSession.Phase.NeedsChatGPT).note!!.contains(expired))

        val downloading = ResearchSession.unansweredPhase(isConnected = false, problem = expired, missing = OnDeviceWriter.Availability.Downloading)
        assertEquals(
            ResearchSession.Phase.NeedsChatGPT("Gemini Nano is still downloading to this phone. Browse again when it’s ready."),
            downloading,
        )

        val stillConnected = ResearchSession.unansweredPhase(isConnected = true, problem = expired, missing = OnDeviceWriter.Availability.NotOffered)
        assertEquals(ResearchSession.Phase.Failed(expired), stillConnected)

        val momentary = ResearchSession.unansweredPhase(isConnected = false, problem = expired, missing = OnDeviceWriter.Availability.Busy)
        assertTrue((momentary as ResearchSession.Phase.Failed).message.contains(expired))
        assertNull((notOffered as ResearchSession.Phase.NeedsChatGPT).note)
    }
}
