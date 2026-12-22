package com.ardia.mobile

import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

class ValidUnicodeTest {
    private val broken = "a\ud83db 😀 \ude00"
    private val repaired = "a\uFFFDb 😀 \uFFFD"

    private fun byCodePoint(text: String): String = text.codePoints().toArray().joinToString("") {
        if (it in 0xD800..0xDFFF) "\uFFFD" else String(Character.toChars(it))
    }

    @Test
    fun everyArrangementOfSurrogatesIsRepaired() {
        val units = listOf('a', 'é', '\uFFFF', '\uD800', '\uD83D', '\uDE00', '\uDFFF')
        var texts = listOf("")
        repeat(5) {
            texts = texts.flatMap { text -> units.map { text + it } }
            for (text in texts) assertEquals(byCodePoint(text), validUnicode(text))
        }
    }

    @Test
    fun ordinaryTextIsNotCopied() {
        for (text in listOf("", "weather in delhi", "חדשות", "家族 👨‍👩‍👧 😀")) assertSame(text, validUnicode(text))
    }

    @Test
    fun everyKindOfCallCarriesRepairedText() = runBlocking {
        val directory = Files.createTempDirectory("ardia-text-tests").toFile()
        try {
            val core = Core.open(CoreConfig(File(directory, "Core").path, null, null, 2u, true))
            assertEquals(repaired, cleanTitle(broken))
            assertEquals(InputKind.Search(repaired), core.omnibox().classify(broken))
            val request = OpenRequest("https://example.com/", broken, TabOrigin.TYPED, false, null, true, null, null, null)
            val opened = core.tabs().apply(TabAction.Open(request), System.currentTimeMillis()).opened!!
            assertEquals(repaired, opened.title)
            assertEquals(repaired, core.tabGroups().create(broken, listOf(opened.id), System.currentTimeMillis()).name)
            core.settings().set(SettingKey.MY_FILTERS, SettingValue.Text(broken))
            assertEquals(SettingValue.Text(repaired), core.settings().get(SettingKey.MY_FILTERS))
            assertEquals(repaired, core.readingList().add("https://example.com/", broken).title)
            val remote = RemoteSuggestions(listOf(broken), listOf(RemoteSite("https://example.com/", broken)))
            core.omnibox().suggest(broken, SuggestOptions(8u, System.currentTimeMillis(), broken, broken, false, remote), null)
            core.shutdown()
        } finally {
            directory.deleteRecursively()
        }
    }
}
