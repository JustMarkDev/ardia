package com.ardia.android.browse

import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.CountedOutcomes
import com.ardia.android.telemetry.TelemetryWords
import com.ardia.browser.PageMediaFloat
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PictureInPictureTest {
    @Test
    fun mainActivityDeclaresPictureInPictureSupport() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        val activity = Regex("""<activity\b[^>]*android:name="\.MainActivity"[^>]*>""").find(manifest)?.value
        assertTrue("MainActivity must declare android:supportsPictureInPicture=\"true\"", activity != null && activity.contains("""android:supportsPictureInPicture="true""""))
    }

    @Test
    fun pictureInPictureOutcomesMapAndDiscloseEveryCount() {
        val expected = mapOf(
            PageMediaFloat.Outcome.Floated.wire to Counted.WebVideosFloated,
            PageMediaFloat.Outcome.Started.wire to Counted.AutoPipStarted,
            PageMediaFloat.Outcome.Refused.wire to Counted.AutoPipRefused,
            PageMediaFloat.Outcome.Returned.wire to Counted.PipReturnedToTab,
        )
        for ((wire, counted) in expected) {
            assertEquals(counted, CountedOutcomes.pictureInPictureOutcome(wire))
            assertTrue(TelemetryWords.disclosedFields.contains(counted.wire))
        }
        assertNull(CountedOutcomes.pictureInPictureOutcome("other"))
    }

    @Test
    fun videoAssistantActionsMapAndDiscloseEveryCount() {
        assertEquals(Counted.VideoAssistantOpened, CountedOutcomes.videoAssistant("opened"))
        assertEquals(Counted.VideoAssistantGestures, CountedOutcomes.videoAssistant("gesture"))
        assertEquals(Counted.VideoAssistantControls, CountedOutcomes.videoAssistant("control"))
        assertNull(CountedOutcomes.videoAssistant("unknown"))
        for (counted in listOf(Counted.VideoAssistantOpened, Counted.VideoAssistantGestures, Counted.VideoAssistantControls)) {
            assertTrue(TelemetryWords.disclosedFields.contains(counted.wire))
        }
    }
}
