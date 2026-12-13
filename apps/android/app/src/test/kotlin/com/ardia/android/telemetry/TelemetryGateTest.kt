package com.ardia.android.telemetry

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.UUID

class MemoryTelemetryStore : TelemetryStore {
    val values = mutableMapOf<String, String>()

    override fun read(key: String): String? = values[key]

    override fun write(key: String, value: String?) {
        if (value == null) values.remove(key) else values[key] = value
    }
}

class ManualScheduler : TelemetryScheduler {
    val timers = mutableListOf<Pair<Long, () -> Unit>>()

    override fun schedule(delayMs: Long, run: () -> Unit): Cancellable {
        val timer = delayMs to run
        timers += timer
        return Cancellable { timers.remove(timer) }
    }

    override fun execute(run: () -> Unit) = run()

    fun fire() {
        val due = timers.toList()
        timers.clear()
        due.forEach { it.second() }
    }
}

class FakePoster : Poster {
    val bodies = mutableListOf<String>()
    val statuses = ArrayDeque<Int>()
    var cancels = 0
    var during: (() -> Unit)? = null

    override fun start(body: String): PostCall {
        bodies += body
        return object : PostCall {
            override fun await(): Int {
                during?.invoke()
                return statuses.removeFirstOrNull() ?: 200
            }

            override fun cancel() {
                cancels++
            }
        }
    }
}

class TelemetryGateTest {
    private val day = 86_400_000L
    private var clock = 1_765_584_000_000L
    private val store = MemoryTelemetryStore()
    private val poster = FakePoster()
    private val scheduler = ManualScheduler()
    private var posting = true
    private val changes = mutableListOf<Boolean>()
    private val facts = DeviceFacts("1.4.0", "16", Environment.Production)

    private fun gate(saved: TelemetryStore = store) = TelemetryGate(
        store = saved,
        poster = poster,
        scheduler = scheduler,
        canPost = { posting },
        newId = { UUID.randomUUID().toString() },
        device = { facts },
        now = { clock },
        onChange = { changes += it },
    )

    @Test
    fun withSharingOffNothingIsQueuedStoredOrPosted() {
        val gate = gate()
        gate.load(settingOn = false)
        gate.capture(PhoneEvent.AppLaunched(PreviousSession.None))
        gate.count(Counted.TabsOpened)
        gate.countingWindow()(Counted.Searches)
        gate.rollDaily()
        gate.markSession(true)
        gate.flushNow()
        scheduler.fire()
        assertEquals(0, gate.pending())
        assertTrue(poster.bodies.isEmpty())
        assertTrue(store.values.isEmpty())
        assertFalse(gate.isSharing())
    }

    @Test
    fun turningSharingOnMakesAnInstallIdAndSendsWhereItWasTurnedOn() {
        val gate = gate()
        gate.load(settingOn = false)
        assertTrue(gate.setSharing(true, SharingSource.Onboarding))
        val id = store.values[TelemetryStore.INSTALL_ID]
        assertTrue(TelemetrySchema.isInstallId(id))
        assertEquals(listOf(false, true), changes)
        assertEquals(listOf(TelemetryGate.FLUSH_DELAY_MS), scheduler.timers.map { it.first })
        scheduler.fire()
        assertEquals(1, poster.bodies.size)
        val body = poster.bodies.single()
        assertTrue(body.contains("\"stringValue\":\"sharing_turned_on\""))
        assertTrue(body.contains("{\"key\":\"source\",\"value\":{\"stringValue\":\"onboarding\"}}"))
        assertTrue(body.contains("{\"key\":\"distinct_id\",\"value\":{\"stringValue\":\"$id\"}}"))
        assertTrue(body.contains("{\"key\":\"service.name\",\"value\":{\"stringValue\":\"ardia-phone\"}}"))
        assertEquals(0, gate.pending())
        assertFalse(gate.setSharing(true, SharingSource.Settings))
    }

    @Test
    fun aConsentCarriedFromAnUpgradeStartsSharingWithoutClaimingATurnOn() {
        val gate = gate()
        gate.load(settingOn = true)
        assertTrue(gate.isSharing())
        assertTrue(TelemetrySchema.isInstallId(store.values[TelemetryStore.INSTALL_ID]))
        assertEquals(0, gate.pending())
    }

    @Test
    fun turningSharingOffDropsTheQueueTheDailyCountsAndTheTimer() {
        val gate = gate()
        gate.load(settingOn = false)
        gate.setSharing(true, SharingSource.Settings)
        gate.count(Counted.TabsOpened)
        gate.markSession(true)
        assertNotNull(store.values[TelemetryStore.DAILY])
        assertTrue(gate.setSharing(false, SharingSource.Settings))
        assertEquals(0, gate.pending())
        assertTrue(scheduler.timers.isEmpty())
        assertNull(store.values[TelemetryStore.DAILY])
        assertNull(store.values[TelemetryStore.SESSION])
        assertNull(store.values[TelemetryStore.SHARING_SINCE])
        gate.flushNow()
        assertTrue(poster.bodies.isEmpty())
        assertNotNull(store.values[TelemetryStore.INSTALL_ID])
    }

    @Test
    fun turningSharingOffMidPostCancelsItAndSendsNothingMore() {
        val gate = gate()
        gate.load(settingOn = false)
        gate.setSharing(true, SharingSource.Settings)
        repeat(TelemetryGate.BATCH_SIZE + 5) { gate.capture(PhoneEvent.PerfLaunch(it.toLong())) }
        poster.during = {
            poster.during = null
            gate.setSharing(false, SharingSource.Settings)
        }
        gate.flushNow()
        assertEquals(1, poster.bodies.size)
        assertEquals(1, poster.cancels)
        assertEquals(0, gate.pending())
    }

    @Test
    fun aCountingWindowFromBeforeSharingWasTurnedOffNeverCountsAgain() {
        val gate = gate()
        gate.load(settingOn = false)
        gate.setSharing(true, SharingSource.Settings)
        val window = gate.countingWindow()
        val capturing = gate.capturingWindow()
        gate.setSharing(false, SharingSource.Settings)
        gate.setSharing(true, SharingSource.Settings)
        val queued = gate.pending()
        window(Counted.TabsOpened)
        capturing(PhoneEvent.PerfLaunch(10))
        assertNull(DailyCounts.parse(store.values[TelemetryStore.DAILY])?.counts?.get(Counted.TabsOpened))
        assertEquals(queued, gate.pending())
    }

    @Test
    fun countsFromAnOldConsentWindowAreDroppedAndBatchedCountsAddUp() {
        val gate = gate()
        gate.load(settingOn = true)
        val window = gate.window()
        gate.countIn(window, Counted.TalkToMeAnswersRead, 3)
        assertEquals(3L, DailyCounts.parse(store.values[TelemetryStore.DAILY])?.counts?.get(Counted.TalkToMeAnswersRead))
        gate.setSharing(false, SharingSource.Settings)
        assertNull(gate.window())
        gate.setSharing(true, SharingSource.Settings)
        gate.countIn(window, Counted.TalkToMeAnswersRead, 3)
        gate.countIn(null, Counted.TalkToMeAnswersRead)
        assertNull(DailyCounts.parse(store.values[TelemetryStore.DAILY])?.counts?.get(Counted.TalkToMeAnswersRead))
    }

    @Test
    fun aPrivateCountingWindowCountsNothing() {
        val gate = gate()
        gate.load(settingOn = true)
        gate.countingWindow { true }(Counted.TabsOpened)
        assertNull(DailyCounts.parse(store.values[TelemetryStore.DAILY])?.counts?.get(Counted.TabsOpened))
    }

    @Test
    fun yesterdaysCountsAreSentOnceTheNextDay() {
        val gate = gate()
        gate.load(settingOn = true)
        gate.count(Counted.TabsOpened)
        gate.count(Counted.TabsOpened)
        gate.count(Counted.DownloadsSaved)
        assertEquals(0, gate.pending())
        clock += day
        gate.rollDaily()
        assertEquals(1, gate.pending())
        gate.rollDaily()
        assertEquals(1, gate.pending())
        scheduler.fire()
        val body = poster.bodies.single()
        assertTrue(body.contains("\"stringValue\":\"usage_counts\""))
        assertTrue(body.contains("{\"key\":\"tabs_opened\",\"value\":{\"intValue\":\"2\"}}"))
        assertTrue(body.contains("{\"key\":\"downloads_saved\",\"value\":{\"intValue\":\"1\"}}"))
        assertTrue(body.contains("{\"key\":\"searches\",\"value\":{\"intValue\":\"0\"}}"))
    }

    @Test
    fun aDayWithNoCountsSendsNothing() {
        val gate = gate()
        gate.load(settingOn = true)
        gate.rollDaily()
        clock += day
        gate.rollDaily()
        assertEquals(0, gate.pending())
    }

    @Test
    fun aFailedPostKeepsTheBatchAndBacksOff() {
        val gate = gate()
        gate.load(settingOn = true)
        gate.capture(PhoneEvent.PerfLaunch(800))
        poster.statuses += listOf(503, 0)
        scheduler.fire()
        assertEquals(1, gate.pending())
        assertEquals(listOf(TelemetryGate.FLUSH_DELAY_MS), scheduler.timers.map { it.first })
        scheduler.fire()
        assertEquals(listOf(TelemetryGate.FLUSH_DELAY_MS * 2), scheduler.timers.map { it.first })
        scheduler.fire()
        assertEquals(0, gate.pending())
        assertEquals(3, poster.bodies.size)
    }

    @Test
    fun aRejectedBatchIsDroppedNotRetried() {
        val gate = gate()
        gate.load(settingOn = true)
        gate.capture(PhoneEvent.PerfLaunch(800))
        poster.statuses += 400
        scheduler.fire()
        assertEquals(0, gate.pending())
        assertTrue(scheduler.timers.isEmpty())
    }

    @Test
    fun developmentBuildsQueueButNeverPost() {
        posting = false
        val gate = gate()
        gate.load(settingOn = true)
        gate.capture(PhoneEvent.PerfLaunch(800))
        scheduler.fire()
        gate.flushNow()
        assertTrue(poster.bodies.isEmpty())
    }

    @Test
    fun theQueueKeepsOnlyTheNewestRecords() {
        val gate = gate()
        gate.load(settingOn = true)
        repeat(TelemetryGate.MAX_QUEUED + 20) { gate.capture(PhoneEvent.PerfLaunch(it.toLong())) }
        assertEquals(TelemetryGate.MAX_QUEUED, gate.pending())
    }

    @Test
    fun aSessionLeftOpenReadsAsUncleanNextLaunch() {
        val first = gate()
        first.load(settingOn = true)
        first.markSession(true)
        assertEquals(PreviousSession.Unclean, gate().previousSession())
        first.markSession(false)
        assertEquals(PreviousSession.Clean, gate().previousSession())
        assertEquals(PreviousSession.None, gate(MemoryTelemetryStore()).previousSession())
    }

    @Test
    fun recordsOutsideTheSchemaAreNeverQueued() {
        val gate = gate()
        gate.load(settingOn = true)
        gate.capture(PhoneEvent.PerfLaunch(TelemetrySchema.MAX_MS + 1))
        gate.capture(PhoneEvent.PerfLaunch(-1))
        assertEquals(0, gate.pending())
    }
}
