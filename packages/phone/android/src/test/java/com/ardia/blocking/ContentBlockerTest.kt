package com.ardia.blocking

import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.dropWhile
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ContentBlockerTest {
    private val catalog = FilterListCatalog(
        "test",
        listOf(
            Fixture.entry("easylist"),
            Fixture.entry("easyprivacy", group = "privacy"),
            Fixture.entry("fanboy-cookiemonster", group = "annoyances", group2 = "cookies"),
        ),
    )

    private fun Fixture.serveSamples() {
        downloader.serve("https://lists.test/easylist.txt", resource("easylist-sample.txt"))
        downloader.serve("https://lists.test/easyprivacy.txt", resource("easyprivacy-sample.txt"))
        downloader.serve("https://lists.test/fanboy-cookiemonster.txt", resource("cookie-sample.txt"))
    }

    @Test
    fun seedsWorkAtOnceAndDownloadedListsJoinAfterTheRefresh() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val blocker = ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope)
            assertEquals(ContentBlockerState.Preparing, blocker.state.value)
            assertTrue(blocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))
            assertFalse(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            blocker.prepare()
            assertEquals(ContentBlockerState.Ready(null), blocker.state.value)
            blocker.refreshIfDue(fixture.clock.now)
            assertEquals(ContentBlockerState.Ready(fixture.clock.now), blocker.state.value)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertTrue(blocker.blocks("https://www.googletagmanager.com/gtm.js", "https://news.test/", false))
            assertFalse(blocker.blocks("https://www.googletagmanager.com/gtm.js", "https://9to5mac.com/", false))
            assertTrue(blocker.engine.stats.blockRules > 400)
        }
    }

    @Test
    fun aListRuleOverBudgetIsLeftOutReportedPerEngineAndTheRestStillBlock() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            fixture.downloader.serve("https://lists.test/easylist.txt", resource("easylist-sample.txt") + "\n/x[a-z]{0,1000}y/\n")
            val reported = java.util.concurrent.CopyOnWriteArrayList<Int>()
            val blocker = ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope, onRegexRulesOverBudget = { reported += it })
            blocker.refreshIfDue(fixture.clock.now)
            assertEquals(1, blocker.engine.stats.regexRulesOverBudget)
            assertEquals("each installed engine reports its distinct rules once", listOf(1), reported.distinct())
            assertFalse(blocker.blocks("https://site.test/xabcy", "https://news.test/", false))
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
        }
    }

    @Test
    fun aRelaunchServesTheCachedListsWithoutTheNetwork() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope).refreshIfDue(fixture.clock.now)
            val calls = fixture.downloader.calls.get()
            fixture.downloader.online = false
            val lists = fixture.lists()
            val relaunched = ContentBlocker(BlockingSettings(fixture.store), lists, fixture.scope)
            relaunched.prepare()
            assertEquals(0, lists.lastBuildStats.parsed)
            assertEquals(3, lists.lastBuildStats.reused)
            assertTrue(relaunched.blocks("https://000491b06a.com/x", "https://news.test/", false))
            relaunched.refreshIfDue(fixture.clock.now)
            assertEquals(calls, fixture.downloader.calls.get())
        }
    }

    @Test
    fun scriptsFollowTheSwitchesAndTheSiteException() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val settings = BlockingSettings(fixture.store)
            val blocker = ContentBlocker(settings, fixture.lists(), fixture.scope)
            blocker.refreshIfDue(fixture.clock.now)
            val start = blocker.scriptsAtDocumentStart("https://fruugo.co.nz/basket")
            assertEquals(2, start.size)
            assertTrue(start[1].contains("#CookieBanner"))
            assertEquals(listOf(BlockingScripts.consent), blocker.scriptsAtDocumentEnd("https://fruugo.co.nz/basket"))
            assertTrue(blocker.scriptsAtDocumentStart("about:blank").isEmpty())

            settings.hidesCookieBanners = false
            assertTrue(blocker.scriptsAtDocumentEnd("https://fruugo.co.nz/basket").isEmpty())
            assertFalse(blocker.scriptsAtDocumentStart("https://fruugo.co.nz/basket").joinToString().contains("#CookieBanner"))
            settings.hidesCookieBanners = true

            assertEquals("Blockers disabled for fruugo.co.nz", blocker.setBlockersEnabled("https://fruugo.co.nz/x", false))
            assertFalse(blocker.blockersEnabled("https://fruugo.co.nz/"))
            assertTrue(blocker.scriptsAtDocumentStart("https://fruugo.co.nz/basket").isEmpty())
            assertTrue(blocker.scriptsAtDocumentEnd("https://fruugo.co.nz/basket").isEmpty())
            assertFalse(blocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://fruugo.co.nz/", false))
            assertEquals("Blockers enabled for fruugo.co.nz", blocker.setBlockersEnabled("https://fruugo.co.nz/x", true))
            assertTrue(blocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://fruugo.co.nz/", false))
            assertNull(blocker.setBlockersEnabled("about:blank", false))
        }
    }

    @Test
    fun aPageFilterBlocksAFrameItsAcceptHeaderGivesAway() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val blocker = ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope)
            blocker.refreshIfDue(fixture.clock.now)
            val counter = BlockedResourceCounter()
            val page = blocker.pageFilter(counter = counter)
            val frame = "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7"
            val offer = "https://offers.example/go?id=1&subaffid=%7Bclick%7D"
            assertFalse(page.blocks(offer, "https://news.test/", false))
            assertFalse(page.blocks(offer, "https://news.test/", false, "*/*"))
            assertTrue(page.blocks(offer, "https://news.test/", false, frame))
            assertFalse(page.blocks(offer, offer, true, frame))
            assertEquals(1, counter.count.value)
        }
    }

    @Test
    fun aPageFilterCountsWhatItBlocksAndKeepsPrivateExemptionsApart() = runBlocking {
        Fixture(catalog).use { fixture ->
            val settings = BlockingSettings(fixture.store)
            val blocker = ContentBlocker(settings, fixture.lists(), fixture.scope)
            val counter = BlockedResourceCounter()
            val page = blocker.pageFilter(isPrivate = true, counter = counter)
            assertTrue(page.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))
            assertTrue(page.blocks("https://ib.adnxs.com/ut/v3", "https://news.test/", false))
            assertFalse(page.blocks("https://news.test/app.js", "https://news.test/", false))
            assertEquals(2, counter.count.value)
            blocker.setBlockersEnabled("https://news.test/", false, isPrivate = true)
            assertFalse(page.blocks("https://ib.adnxs.com/ut/v3", "https://news.test/", false))
            assertTrue(blocker.blocks("https://ib.adnxs.com/ut/v3", "https://news.test/", false))
            assertEquals(2, counter.count.value)
            counter.reset()
            assertEquals(0, counter.count.value)
        }
    }

    @Test
    fun aFailedBuildFromCachedListsKeepsSeedsDiscardsCacheReportsFailureAndRecoversOnRetry() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope).refreshIfDue(fixture.clock.now)
            val lists = fixture.lists()
            assertTrue(lists.sourceFile("easylist").isFile)
            assertTrue(lists.compiledFile("easylist").isFile)
            val failNext = AtomicBoolean(true)
            val failures = AtomicInteger(0)
            val installed = AtomicInteger(0)
            val blocker = ContentBlocker(
                BlockingSettings(fixture.store),
                lists,
                fixture.scope,
                onEngineInstalled = { installed.incrementAndGet() },
                onEngineBuildFailed = { failures.incrementAndGet() },
                engineBuilder = { sources ->
                    if (sources.any { it.list.id == "easylist" } && failNext.getAndSet(false)) {
                        throw IllegalStateException("corrupt cached engine build")
                    }
                    FilterEngine.build(sources)
                },
            )
            blocker.prepare()
            assertEquals(1, failures.get())
            assertEquals(0, installed.get())
            assertTrue(blocker.state.value is ContentBlockerState.Failed)
            assertTrue(blocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))
            assertFalse(lists.sourceFile("easylist").exists())
            assertFalse(lists.compiledFile("easylist").exists())

            val downloadsBefore = fixture.downloader.calls.get()
            blocker.refreshIfDue(fixture.clock.now)
            assertTrue(fixture.downloader.calls.get() > downloadsBefore)
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertEquals(1, installed.get())
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
        }
    }

    @Test
    fun aPersistentlyFailingListStopsRetryingAtTheBoundSoColdStartsDoNotLoop() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope).refreshIfDue(fixture.clock.now)

            val firstAttempts = AtomicInteger(0)
            val firstFailures = AtomicInteger(0)
            val firstBlocker = ContentBlocker(
                BlockingSettings(fixture.store),
                fixture.lists(),
                fixture.scope,
                onEngineBuildFailed = { firstFailures.incrementAndGet() },
                engineBuilder = { sources ->
                    if (sources.any { it.list.id == "easylist" }) {
                        firstAttempts.incrementAndGet()
                        throw StackOverflowError("bad list")
                    }
                    FilterEngine.build(sources)
                },
            )
            firstBlocker.prepare()
            firstBlocker.refreshIfDue(fixture.clock.now)
            assertEquals(FilterLists.MAX_BUILD_RETRIES, firstAttempts.get())
            assertEquals(FilterLists.MAX_BUILD_RETRIES, firstFailures.get())
            assertTrue(firstBlocker.state.value is ContentBlockerState.Failed)
            assertTrue(firstBlocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))

            val downloadsAfterExhaustion = fixture.downloader.calls.get()
            val secondAttempts = AtomicInteger(0)
            val secondFailures = AtomicInteger(0)
            val secondBlocker = ContentBlocker(
                BlockingSettings(fixture.store),
                fixture.lists(),
                fixture.scope,
                onEngineBuildFailed = { secondFailures.incrementAndGet() },
                engineBuilder = { sources ->
                    if (sources.any { it.list.id == "easylist" }) {
                        secondAttempts.incrementAndGet()
                        throw StackOverflowError("bad list")
                    }
                    FilterEngine.build(sources)
                },
            )
            secondBlocker.prepare()
            secondBlocker.refreshIfDue(fixture.clock.now)
            assertEquals(0, secondAttempts.get())
            assertEquals(0, secondFailures.get())
            assertEquals(downloadsAfterExhaustion, fixture.downloader.calls.get())
            assertTrue(secondBlocker.state.value is ContentBlockerState.Failed)
            assertTrue(secondBlocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))

            val recovered = AtomicInteger(0)
            val manualBlocker = ContentBlocker(
                BlockingSettings(fixture.store),
                fixture.lists(),
                fixture.scope,
                onEngineInstalled = { recovered.incrementAndGet() },
            )
            manualBlocker.refreshIfDue(fixture.clock.now, force = true)
            assertTrue(manualBlocker.state.value is ContentBlockerState.Ready)
            assertTrue(recovered.get() >= 1)
            assertTrue(manualBlocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
        }
    }

    @Test
    fun aFailedUpdateKeepsThePreviousEngineBlockingUntilALaterBuildSucceeds() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val shouldFail = AtomicBoolean(false)
            val failures = AtomicInteger(0)
            val blocker = ContentBlocker(
                BlockingSettings(fixture.store),
                fixture.lists(),
                fixture.scope,
                onEngineBuildFailed = { failures.incrementAndGet() },
                engineBuilder = { sources ->
                    if (shouldFail.get() && sources.any { it.list.id == "easylist" }) {
                        throw RuntimeException("broken update")
                    }
                    FilterEngine.build(sources)
                },
            )
            blocker.refreshIfDue(fixture.clock.now)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))

            shouldFail.set(true)
            fixture.downloader.serve("https://lists.test/easylist.txt", resource("easylist-sample.txt") + "\n||fresh-ad.example^\n")
            blocker.refreshIfDue(fixture.clock.now, force = true)
            assertEquals(1, failures.get())
            assertTrue(blocker.state.value is ContentBlockerState.Failed)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertFalse(blocker.blocks("https://fresh-ad.example/ad.js", "https://news.test/", false))

            shouldFail.set(false)
            blocker.refreshIfDue(fixture.clock.now, force = true)
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertTrue(blocker.blocks("https://fresh-ad.example/ad.js", "https://news.test/", false))
        }
    }

    @Test
    fun cancellationDuringBuildPropagatesWithoutCountingFailureOrDiscardingCache() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope).refreshIfDue(fixture.clock.now)
            val lists = fixture.lists()
            val failures = AtomicInteger(0)
            val cancelOnce = AtomicBoolean(true)
            val blocker = ContentBlocker(
                BlockingSettings(fixture.store),
                lists,
                fixture.scope,
                onEngineBuildFailed = { failures.incrementAndGet() },
                engineBuilder = { sources ->
                    if (sources.any { it.list.id == "easylist" } && cancelOnce.getAndSet(false)) {
                        throw CancellationException("caller cancelled")
                    }
                    FilterEngine.build(sources)
                },
            )
            var caught: Throwable? = null
            try {
                blocker.prepare()
            } catch (error: Throwable) {
                caught = error
            }
            assertTrue(caught is CancellationException)
            assertEquals(0, failures.get())
            assertTrue(lists.sourceFile("easylist").isFile)
            assertTrue(lists.compiledFile("easylist").isFile)

            blocker.prepare()
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
        }
    }

    @Test
    fun offlineUpdateNowRetriesAndRestoresQuarantinedMyFiltersAfterADownloadedListBuild() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.downloader.online = false
            val lists = fixture.lists()
            lists.applyMyFilters("||owner-only.example^")
            val failOwner = AtomicBoolean(true)
            val ownerAttempts = AtomicInteger(0)
            val blocker = ContentBlocker(
                BlockingSettings(fixture.store),
                lists,
                fixture.scope,
                workDispatcher = Dispatchers.Default,
                engineBuilder = { sources ->
                    if (sources.any { it.isOwner }) {
                        ownerAttempts.incrementAndGet()
                        if (failOwner.get()) throw IllegalStateException("owner rules failed")
                    }
                    FilterEngine.build(sources)
                },
            )
            blocker.prepare()
            assertEquals(1, ownerAttempts.get())
            assertTrue(blocker.state.value is ContentBlockerState.Failed)
            assertTrue(lists.hasUnrecoveredBuildFailure)
            assertFalse(blocker.blocks("https://owner-only.example/ad.js", "https://news.test/", false))

            fixture.downloader.online = true
            fixture.serveSamples()
            blocker.refreshIfDue(fixture.clock.now)
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertFalse(blocker.blocks("https://owner-only.example/ad.js", "https://news.test/", false))
            assertTrue(lists.hasUnrecoveredBuildFailure)

            fixture.downloader.online = false
            failOwner.set(false)
            blocker.refreshIfDue(fixture.clock.now, force = true)
            assertEquals(2, ownerAttempts.get())
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertFalse(lists.hasUnrecoveredBuildFailure)
            assertEquals(1, lists.state.value.myFiltersResult.ruleCount)
            assertTrue(blocker.blocks("https://owner-only.example/ad.js", "https://news.test/", false))
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
        }
    }

    @Test
    fun aStaleFailedInstallDoesNotEvictANewerRevisionsDiskCacheOrBreakOfflineRestart() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope).refreshIfDue(fixture.clock.now)

            val lists = fixture.lists()
            val firstBuildEntered = CompletableDeferred<Unit>()
            val releaseFirstBuild = CompletableDeferred<Unit>()
            val failFirst = AtomicBoolean(true)
            val blocker = ContentBlocker(
                BlockingSettings(fixture.store),
                lists,
                fixture.scope,
                workDispatcher = Dispatchers.Default,
                engineBuilder = { sources ->
                    if (sources.any { it.list.id == "easylist" } && failFirst.getAndSet(false)) {
                        firstBuildEntered.complete(Unit)
                        runBlocking { releaseFirstBuild.await() }
                        throw IllegalStateException("stale v1 build failed")
                    }
                    FilterEngine.build(sources)
                },
            )

            val prepareJob = async { blocker.prepare() }
            firstBuildEntered.await()

            fixture.clock.advanceDays(1.0)
            fixture.downloader.serve(
                "https://lists.test/easylist.txt",
                resource("easylist-sample.txt") + "\n||v2-only.example^\n",
                etag = "\"v2\"",
            )
            lists.updateNow()
            val newerRevision = lists.compiled.value!!.revision
            assertTrue(newerRevision > 1L)

            releaseFirstBuild.complete(Unit)
            prepareJob.await()
            blocker.syncEngine()

            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertTrue(lists.sourceFile("easylist").isFile)
            assertTrue(lists.compiledFile("easylist").isFile)
            assertEquals(fixture.clock.now, lists.list("easylist")?.updatedAt)
            assertTrue(blocker.blocks("https://v2-only.example/ad.js", "https://news.test/", false))

            fixture.downloader.online = false
            val relaunchedLists = fixture.lists()
            val relaunchedBlocker = ContentBlocker(BlockingSettings(fixture.store), relaunchedLists, fixture.scope)
            relaunchedBlocker.prepare()
            assertEquals(0, relaunchedLists.lastBuildStats.parsed)
            assertEquals(3, relaunchedLists.lastBuildStats.reused)
            assertTrue(relaunchedBlocker.state.value is ContentBlockerState.Ready)
            assertTrue(relaunchedBlocker.blocks("https://v2-only.example/ad.js", "https://news.test/", false))
        }
    }

    @Test
    fun discardFailedCacheOnlyEvictsListsMatchingTheFailedSourceSnapshot() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val lists = fixture.lists()
            lists.updateNow()
            val failedSnapshot = lists.compiled.value!!

            val replacedSource = lists.sourceFile("easylist")
            val updatedText = replacedSource.readText() + "\n||replacement-v2.example^\n"
            replacedSource.writeText(updatedText)
            replacedSource.setLastModified(replacedSource.lastModified() + 2_000L)

            lists.discardFailedCache(failedSnapshot)

            assertTrue(lists.sourceFile("easylist").isFile)
            assertTrue(lists.compiledFile("easylist").isFile)
            assertEquals(fixture.clock.now, lists.list("easylist")?.updatedAt)
            assertFalse(lists.sourceFile("easyprivacy").exists())
            assertFalse(lists.compiledFile("easyprivacy").exists())
            assertNull(lists.list("easyprivacy")?.updatedAt)
        }
    }

    @Test
    fun aDiscardedEngineIsOnlyGoneOnceItsBuildErrorShows() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val lists = fixture.lists()
            lists.updateNow()
            val errorWhenDiscarded = async(Dispatchers.Unconfined) {
                lists.compiled.dropWhile { it == null }.first { it == null }
                lists.state.value.buildError
            }

            lists.discardFailedCache(lists.compiled.value!!)

            assertEquals(FilterLists.ENGINE_BUILD_ERROR, errorWhenDiscarded.await())
        }
    }

    @Test
    fun offlineUpdateNowAfterAFailedUpdateKeepsTheWorkingEngineEvenWithMyFiltersWhileDisablingAllListsClearsIt() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            val shouldFail = AtomicBoolean(false)
            val lists = fixture.lists()
            lists.applyMyFilters("||my-custom-rule.example^")
            val blocker = ContentBlocker(
                BlockingSettings(fixture.store),
                lists,
                fixture.scope,
                engineBuilder = { sources ->
                    if (shouldFail.get() && sources.any { it.list.id == "easylist" }) {
                        throw RuntimeException("broken update")
                    }
                    FilterEngine.build(sources)
                },
            )
            blocker.refreshIfDue(fixture.clock.now)
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertTrue(blocker.blocks("https://my-custom-rule.example/ad.js", "https://news.test/", false))

            shouldFail.set(true)
            fixture.downloader.serve("https://lists.test/easylist.txt", resource("easylist-sample.txt") + "\n||broken-v2.example^\n")
            blocker.refreshIfDue(fixture.clock.now, force = true)
            assertTrue(blocker.state.value is ContentBlockerState.Failed)
            assertEquals(FilterLists.ENGINE_BUILD_ERROR, lists.state.value.buildError)
            assertFalse(lists.sourceFile("easylist").exists())
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertTrue(blocker.blocks("https://my-custom-rule.example/ad.js", "https://news.test/", false))

            shouldFail.set(false)
            fixture.downloader.online = false
            blocker.refreshIfDue(fixture.clock.now, force = true)
            assertTrue(blocker.state.value is ContentBlockerState.Failed)
            assertEquals(FilterLists.ENGINE_BUILD_ERROR, lists.state.value.buildError)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertTrue(blocker.blocks("https://my-custom-rule.example/ad.js", "https://news.test/", false))

            lists.setEnabled("easylist", false).join()
            lists.setEnabled("easyprivacy", false).join()
            lists.setEnabled("fanboy-cookiemonster", false).join()
            blocker.syncEngine()
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertFalse(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertTrue(blocker.blocks("https://my-custom-rule.example/ad.js", "https://news.test/", false))
            assertTrue(blocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))
        }
    }

    @Test
    fun disablingACachedListRemovesItsRulesEvenWhenAnotherEnabledListHasNoCache() = runBlocking {
        val twoListCatalog = FilterListCatalog(
            "test",
            listOf(
                Fixture.entry("easylist"),
                Fixture.entry("easyprivacy", off = true, group = "privacy"),
            ),
        )
        Fixture(twoListCatalog).use { fixture ->
            fixture.downloader.serve("https://lists.test/easylist.txt", resource("easylist-sample.txt"))
            val lists = fixture.lists()
            val blocker = ContentBlocker(BlockingSettings(fixture.store), lists, fixture.scope)
            blocker.refreshIfDue(fixture.clock.now)
            assertTrue(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))

            fixture.downloader.online = false
            lists.setEnabled("easyprivacy", true).join()
            assertFalse(lists.sourceFile("easyprivacy").exists())

            lists.setEnabled("easylist", false).join()
            blocker.syncEngine()
            assertTrue(blocker.state.value is ContentBlockerState.Ready)
            assertFalse(blocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
            assertTrue(blocker.blocks("https://securepubads.g.doubleclick.net/gpt.js", "https://news.test/", false))
        }
    }

    @Test
    fun aSingleCachedBuildFailureRemainsReportedAcrossAnOfflineRestartUntilListsRecover() = runBlocking {
        Fixture(catalog).use { fixture ->
            fixture.serveSamples()
            ContentBlocker(BlockingSettings(fixture.store), fixture.lists(), fixture.scope).refreshIfDue(fixture.clock.now)

            val failingBlocker = ContentBlocker(
                BlockingSettings(fixture.store),
                fixture.lists(),
                fixture.scope,
                engineBuilder = { sources ->
                    if (sources.any { it.list.id == "easylist" }) throw IllegalStateException("bad cached build")
                    FilterEngine.build(sources)
                },
            )
            failingBlocker.prepare()
            assertTrue(failingBlocker.state.value is ContentBlockerState.Failed)

            fixture.downloader.online = false
            val offlineLists = fixture.lists()
            assertEquals(FilterLists.ENGINE_BUILD_ERROR, offlineLists.state.value.buildError)
            assertTrue(offlineLists.hasUnrecoveredBuildFailure)
            val offlineBlocker = ContentBlocker(BlockingSettings(fixture.store), offlineLists, fixture.scope)
            offlineBlocker.prepare()
            assertTrue(offlineBlocker.state.value is ContentBlockerState.Failed)
            assertEquals(FilterLists.ENGINE_BUILD_ERROR, offlineLists.state.value.buildError)
            assertFalse(offlineBlocker.blocks("https://000491b06a.com/x", "https://news.test/", false))

            fixture.clock.advanceDays(2.0)
            val afterCooldownLists = fixture.lists()
            val afterCooldownBlocker = ContentBlocker(BlockingSettings(fixture.store), afterCooldownLists, fixture.scope)
            afterCooldownBlocker.prepare()
            assertTrue(afterCooldownBlocker.state.value is ContentBlockerState.Failed)
            assertEquals(FilterLists.ENGINE_BUILD_ERROR, afterCooldownLists.state.value.buildError)

            fixture.downloader.online = true
            afterCooldownBlocker.refreshIfDue(fixture.clock.now)
            assertTrue(afterCooldownBlocker.state.value is ContentBlockerState.Ready)
            assertNull(afterCooldownLists.state.value.buildError)
            assertFalse(afterCooldownLists.hasUnrecoveredBuildFailure)
            assertTrue(afterCooldownBlocker.blocks("https://000491b06a.com/x", "https://news.test/", false))
        }
    }
}
