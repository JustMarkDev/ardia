package com.ardia.android.reading

import com.ardia.android.chatgpt.ChatGPTAccount
import com.ardia.android.chatgpt.ChatGPTLoopback
import com.ardia.chatgpt.ChatGPTFailure
import com.ardia.chatgpt.LoopbackRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReaderLookTest {
    private class MemoryStore : ChoiceStore {
        val values = HashMap<String, Any>()
        override fun flag(key: String, fallback: Boolean) = values[key] as? Boolean ?: fallback
        override fun text(key: String) = values[key] as? String
        override fun number(key: String, fallback: Float) = values[key] as? Float ?: fallback
        override fun putFlag(key: String, value: Boolean) {
            values[key] = value
        }
        override fun putText(key: String, value: String) {
            values[key] = value
        }
        override fun putNumber(key: String, value: Float) {
            values[key] = value
        }
    }

    @Test
    fun startsLikeExpoReader() {
        val look = ReadingChoices(MemoryStore()).readerLook.value
        assertEquals(ReaderLook.DEFAULT_STEP, look.step)
        assertTrue(look.serif)
        assertNull(look.theme)
        assertEquals(19f, look.bodySize, 0.001f)
        assertEquals(ReaderTheme.Dark, look.shownTheme(systemDark = true))
        assertEquals(ReaderTheme.Light, look.shownTheme(systemDark = false))
    }

    @Test
    fun stepsStopAtTheEndsAndPersist() {
        val store = MemoryStore()
        val choices = ReadingChoices(store)
        repeat(10) { choices.stepReader(larger = true) }
        assertTrue(choices.readerLook.value.isLargest)
        assertEquals(19f * 1.6f, choices.readerLook.value.bodySize, 0.001f)
        assertFalse(choices.stepReader(larger = true))
        assertTrue(choices.chooseReaderTheme(ReaderTheme.Sepia))
        assertTrue(choices.chooseReaderSerif(false))
        val reopened = ReadingChoices(store).readerLook.value
        assertEquals(ReaderLook.STEPS.lastIndex, reopened.step)
        assertEquals(ReaderTheme.Sepia, reopened.theme)
        assertFalse(reopened.serif)
    }

    @Test
    fun headerMatchesExpo() {
        assertEquals(1, ReaderLook.readingMinutes(0))
        assertEquals(4, ReaderLook.readingMinutes(1000))
        assertEquals("Site · Ada", ReaderLook.source("Site", "Ada"))
        assertEquals("Site", ReaderLook.source("Site", null))
        assertNull(ReaderLook.source("", null))
        assertEquals(0.75f, ReaderLook.leadAspect(100, 400)!!, 0.001f)
        assertEquals(2f, ReaderLook.leadAspect(800, 400)!!, 0.001f)
        assertNull(ReaderLook.leadAspect(1, 400))
    }

    @Test
    fun signInReturnsToThisAppNotExpo() {
        val finished = String(ChatGPTLoopback.response(LoopbackRequest.Reply.Finish(LoopbackRequest.Outcome.Incomplete), ChatGPTLoopback.RETURN_URL))
        assertTrue(finished.startsWith("HTTP/1.1 302 Found\r\n"))
        assertTrue(finished.contains("Location: ardiarust-chatgpt://signed-in\r\n"))
        assertFalse(finished.contains("ardia-chatgpt://"))
        assertTrue(String(ChatGPTLoopback.response(LoopbackRequest.Reply.NotFound, ChatGPTLoopback.RETURN_URL)).startsWith("HTTP/1.1 404"))
    }

    @Test
    fun failuresReportAsFixedWords() {
        assertEquals("usage_limit", ChatGPTAccount.failureKind(ChatGPTFailure.UsageLimit))
        assertEquals("rejected", ChatGPTAccount.failureKind(ChatGPTFailure.Rejected(401)))
        assertEquals("cancelled", ChatGPTAccount.failureKind(ChatGPTFailure.Cancelled))
    }
}
