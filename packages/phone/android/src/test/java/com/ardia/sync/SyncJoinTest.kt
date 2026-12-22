package com.ardia.sync

import com.ardia.sync.core.RecoveryPhrase
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SyncJoinTest {
    @Test
    fun theScannedCodeIsAcceptedOnlyWhenItIsAValidPhrase() {
        val words = RecoveryPhrase.words(RecoveryPhrase.generateEntropy())
        val phrase = words.joinToString(" ")
        assertEquals(phrase, SyncJoin.phraseFromCode("  $phrase\n"))
        val kit = words.withIndex().joinToString("\n") { "${it.index + 1}. ${it.value.uppercase()}" }
        assertEquals(kit, SyncJoin.phraseFromCode(kit))
        assertNull(SyncJoin.phraseFromCode("https://ardia.dev/"))
        assertNull(SyncJoin.phraseFromCode(words.dropLast(1).joinToString(" ")))
        assertNull(SyncJoin.phraseFromCode(""))
        val swapped = words.toMutableList().apply { add(0, removeAt(1)) }
        if (runCatching { RecoveryPhrase.entropy(swapped.joinToString(" ")) }.isFailure) assertNull(SyncJoin.phraseFromCode(swapped.joinToString(" ")))
    }

    @Test
    fun typedWordsGetACounterAndTheIPhonesProblems() {
        val words = RecoveryPhrase.words(RecoveryPhrase.generateEntropy())
        assertEquals(PhraseCheck(0, "0/24 words", false, null, false), SyncJoin.check(""))
        assertEquals("3/24 words", SyncJoin.check("abandon, ability able").counterText)
        val tooMany = SyncJoin.check((words + "abandon").joinToString(" "))
        assertTrue(tooMany.isTooLong)
        assertEquals("too many words", tooMany.counterText)
        assertNull(tooMany.problem)
        val unknown = SyncJoin.check((words.dropLast(1) + "zzzzzz").joinToString(" "))
        assertEquals("“zzzzzz” is not a valid recovery phrase word.", unknown.problem)
        assertEquals(PhraseFooter("“zzzzzz” is not a valid recovery phrase word.", PhraseFooter.Tone.PROBLEM), SyncJoin.footer(unknown))
        val good = SyncJoin.check(words.joinToString(" "))
        assertTrue(good.isValid)
        assertEquals(PhraseFooter("All 24 words check out.", PhraseFooter.Tone.GOOD), SyncJoin.footer(good))
        assertEquals(PhraseFooter(SyncJoin.MAC_HINT, PhraseFooter.Tone.HINT), SyncJoin.footer(SyncJoin.check("abandon")))
        val abbreviated = SyncJoin.check(words.joinToString(" ") { it.take(4) })
        assertTrue(abbreviated.isValid)
    }

    @Test
    fun everyConnectFailureHasWordsAndConnectedHasNone() {
        assertNull(ConnectResult.Connected.message)
        for (result in listOf(ConnectResult.Mismatch, ConnectResult.NoSyncData, ConnectResult.FolderUnavailable, ConnectResult.KeyStoreFailed, ConnectResult.Busy)) {
            assertTrue(result.message!!.isNotBlank())
            assertFalse(result.message!!.contains("\u2014"))
        }
        assertEquals("Recovery phrase must be exactly 24 words.", ConnectResult.InvalidPhrase("Recovery phrase must be exactly 24 words.").message)
    }
}
