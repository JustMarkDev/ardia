package com.ardia.android.reading

import com.ardia.browser.ReadableContent
import com.ardia.research.ResearchLink
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ReadingSessionsTest {
    private val article = listOf(
        "Sourdough bread rises because wild yeast and lactic acid bacteria ferment the flour over many hours.",
        "Bakers keep a starter alive by feeding it equal weights of flour and water every day at room temperature.",
        "A longer cold proof in the fridge gives the loaf a more sour flavour and a crust that blisters in the oven.",
        "Most home bakers bake sourdough in a heavy covered pot so the steam stays in while the crust sets.",
    )

    private fun content(url: String) = ReadableContent(
        url = url, title = "Sourdough", siteName = "Bread", byline = null, excerpt = null, leadImage = null,
        language = "en", paragraphs = article, html = "", wordCount = 80, isArticle = true,
    )

    private class FakeModel(private val ready: ModelReadiness) : OnDeviceModel {
        var calls = 0
        override val name = "Test Model"
        override suspend fun readiness() = ready
        override suspend fun warmUp() {}
        override suspend fun characterBudget() = 4_000
        override suspend fun fit(instructions: String, characters: Int, prompt: (Int) -> String) = prompt(characters)
        override suspend fun stream(instructions: String, prompt: String, onText: (String) -> Unit) {
            calls++
            onText("- Wild yeast ferments the dough [1]")
        }
        override fun writingFailed(error: Exception?) = ModelReadiness.Missing("Test Model couldn’t answer", "write_failed", isMomentary = true)
    }

    private class FakeCloud : CloudWriter {
        override val isConnected: StateFlow<Boolean> = MutableStateFlow(true)
        var calls = 0
        override suspend fun stream(instructions: String, prompt: String, onText: (String) -> Unit): String {
            calls++
            onText("- Written on the plan [1]")
            return "gpt-test"
        }
    }

    private inner class FakeWeb : ResearchWeb {
        override suspend fun search(query: String) = listOf(ResearchLink("https://bread.example/a", "Bread"))
        override suspend fun read(link: ResearchLink) = content(link.url)
        override fun finish() {}
        override fun takeRefusedPrivateAddress() = false
    }

    private val missing = ModelReadiness.Missing("Test Model isn’t on this phone", "not_offered", isMomentary = false, isOffered = false)

    @Test
    fun summaryQuotesKeyLinesWhenNoModelCanWrite() = runTest {
        val session = PageSummary(PageSummary.Trigger.Pinch, "p", 0, false, "", "https://bread.example/a", SummaryWriterChoice.OnDevice, FakeModel(missing), null, { content("https://bread.example/a") }, { true }, StandardTestDispatcher(testScheduler))
        session.start()
        testScheduler.advanceUntilIdle()
        assertEquals(PageSummary.Phase.Done, session.phase)
        assertEquals(PageSummary.Writer.Excerpts, session.writer)
        assertTrue(session.text.startsWith("- "))
    }

    @Test
    fun incognitoSummaryStaysOnPhoneUntilAsked() = runTest {
        val cloud = FakeCloud()
        val model = FakeModel(ModelReadiness.Ready)
        val session = PageSummary(PageSummary.Trigger.Menu, "p", 0, true, "", "https://bread.example/a", SummaryWriterChoice.ChatGPT, model, cloud, { content("https://bread.example/a") }, { true }, StandardTestDispatcher(testScheduler))
        session.start()
        testScheduler.advanceUntilIdle()
        assertEquals(0, cloud.calls)
        assertEquals(PageSummary.Writer.OnDevice, session.writer)
        assertTrue(session.canUseChatGPTOnPrivate)
        session.useChatGPTOnPrivate()
        testScheduler.advanceUntilIdle()
        assertEquals(1, cloud.calls)
        assertEquals(PageSummary.Writer.ChatGPT("gpt-test"), session.writer)
    }

    @Test
    fun chosenChatGPTWritesNormalPages() = runTest {
        val cloud = FakeCloud()
        val session = PageSummary(PageSummary.Trigger.Menu, "p", 0, false, "", "https://bread.example/a", SummaryWriterChoice.ChatGPT, FakeModel(ModelReadiness.Ready), cloud, { content("https://bread.example/a") }, { true }, StandardTestDispatcher(testScheduler))
        session.start()
        testScheduler.advanceUntilIdle()
        assertEquals(1, cloud.calls)
        assertEquals(PageSummary.Writer.ChatGPT("gpt-test"), session.writer)
    }

    @Test
    fun browseForMeQuotesCitedLinesWithoutAModel() = runTest {
        val session = BrowseForMe("why does sourdough rise", false, FakeWeb(), FakeModel(missing), null, StandardTestDispatcher(testScheduler))
        session.start()
        testScheduler.advanceUntilIdle()
        assertEquals(BrowseForMe.Phase.Done, session.phase)
        assertEquals(BrowseForMe.Writer.Excerpts, session.writer)
        assertTrue(session.answer.contains("[1]"))
    }

    @Test
    fun incognitoBrowseForMeNeverReachesTheCloudUnasked() = runTest {
        val cloud = FakeCloud()
        val session = BrowseForMe("why does sourdough rise", true, FakeWeb(), FakeModel(ModelReadiness.Ready), cloud, StandardTestDispatcher(testScheduler))
        session.start()
        testScheduler.advanceUntilIdle()
        assertEquals(0, cloud.calls)
        assertEquals(BrowseForMe.Writer.OnDevice, session.writer)
        assertTrue(session.canUseChatGPTOnPrivate)
    }

    @Test
    fun excerptsSkipDuplicatesAndShortLines() {
        val lines = PageExcerpts.lines(content("https://bread.example/a").copy(excerpt = article[0], paragraphs = listOf("Short.") + article))
        assertEquals(4, lines.lines().size)
        assertEquals(1, lines.lines().count { it.contains("wild yeast") })
    }
}
