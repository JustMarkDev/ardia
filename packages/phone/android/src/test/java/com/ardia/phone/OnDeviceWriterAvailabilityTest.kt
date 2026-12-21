package com.ardia.phone

import com.ardia.chatgpt.ChatGPTFailure
import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.common.GenAiException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class OnDeviceWriterAvailabilityTest {
    private fun failure(code: Int) = OnDeviceWriter.Availability.of(GenAiException(IllegalStateException("AICore"), code))

    @Test
    fun aStatusAnswerMapsToWhatThePhoneCanDo() {
        assertEquals(OnDeviceWriter.Availability.Available, OnDeviceWriter.Availability.of(FeatureStatus.AVAILABLE))
        assertEquals(OnDeviceWriter.Availability.Downloading, OnDeviceWriter.Availability.of(FeatureStatus.DOWNLOADABLE))
        assertEquals(OnDeviceWriter.Availability.Downloading, OnDeviceWriter.Availability.of(FeatureStatus.DOWNLOADING))
        assertEquals(OnDeviceWriter.Availability.NotOffered, OnDeviceWriter.Availability.of(FeatureStatus.UNAVAILABLE))
    }

    @Test
    fun anAICoreErrorIsNeverReportedAsAPhoneThatCantRunTheModel() {
        assertEquals(OnDeviceWriter.Availability.NeedsUpdate, failure(GenAiException.ErrorCode.AICORE_INCOMPATIBLE))
        assertEquals(OnDeviceWriter.Availability.NeedsUpdate, failure(GenAiException.ErrorCode.NEEDS_SYSTEM_UPDATE))
        assertEquals(OnDeviceWriter.Availability.SettingUp, failure(GenAiException.ErrorCode.FEATURE_NOT_FOUND))
        assertEquals(OnDeviceWriter.Availability.NeedsSpace, failure(GenAiException.ErrorCode.NOT_ENOUGH_DISK_SPACE))
        assertEquals(OnDeviceWriter.Availability.Busy, failure(GenAiException.ErrorCode.BUSY))
        assertEquals(OnDeviceWriter.Availability.Busy, failure(GenAiException.ErrorCode.PER_APP_BATTERY_USE_QUOTA_EXCEEDED))
        assertEquals(OnDeviceWriter.Availability.Busy, failure(GenAiException.ErrorCode.BACKGROUND_USE_BLOCKED))
        assertEquals(OnDeviceWriter.Availability.NotOffered, failure(GenAiException.ErrorCode.NOT_AVAILABLE))
        assertEquals(OnDeviceWriter.Availability.Failed, failure(GenAiException.ErrorCode.UNKNOWN))
        assertEquals(OnDeviceWriter.Availability.Failed, OnDeviceWriter.Availability.of(IllegalStateException("binder died")))
    }

    @Test
    fun aWriteOrDownloadFailureKeepsAICoresReasonAndOtherwiseSaysWhichStepFailed() {
        val busy = GenAiException(IllegalStateException("AICore"), GenAiException.ErrorCode.BUSY)
        val full = GenAiException(IllegalStateException("AICore"), GenAiException.ErrorCode.NOT_ENOUGH_DISK_SPACE)
        assertEquals(OnDeviceWriter.Availability.Busy, OnDeviceWriter.Availability.ofWriting(busy))
        assertEquals(OnDeviceWriter.Availability.WriteFailed, OnDeviceWriter.Availability.ofWriting(IllegalStateException("Gemini Nano returned nothing")))
        assertEquals(OnDeviceWriter.Availability.WriteFailed, OnDeviceWriter.Availability.ofWriting(null))
        assertEquals(OnDeviceWriter.Availability.NeedsSpace, OnDeviceWriter.Availability.ofDownload(full))
        assertEquals(OnDeviceWriter.Availability.DownloadFailed, OnDeviceWriter.Availability.ofDownload(GenAiException(IllegalStateException("AICore"), GenAiException.ErrorCode.UNKNOWN)))
        assertEquals("write_failed", OnDeviceWriter.Availability.WriteFailed.telemetry)
        assertEquals("download_failed", OnDeviceWriter.Availability.DownloadFailed.telemetry)
    }

    @Test
    fun aPhoneStillFetchingAICoresConfigurationIsAskedAgainInsteadOfSentToChatGPT() {
        val settingUp = failure(606)
        assertEquals(OnDeviceWriter.Availability.SettingUp, settingUp)
        assertTrue(settingUp.isMomentary)
        assertFalse(OnDeviceWriter.Availability.NeedsUpdate.isMomentary)
        assertEquals("errors", settingUp.telemetry)
        val reason = settingUp.reason.orEmpty()
        assertTrue(reason.contains("configuration"))
        assertFalse(reason.contains("update"))
    }

    @Test
    fun everyMissingModelExplainsItselfAndIsCounted() {
        for (availability in OnDeviceWriter.Availability.entries.filter { it != OnDeviceWriter.Availability.Available }) {
            assertFalse(availability.reason.isNullOrBlank())
            assertFalse(availability.telemetry.isNullOrBlank())
        }
    }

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
