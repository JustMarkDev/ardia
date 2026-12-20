package com.ardia.android.telemetry

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TelemetryFormatTest {
    private val facts = DeviceFacts("1.4.0", "16", Environment.Test)
    private val id = "0f8fad5b-d9cb-469f-a165-70867728950e"
    private val session = "7c9e6679-7425-40de-944b-e07fc1f90ae7"

    private val everyEvent: List<PhoneEvent> = listOf(
        PhoneEvent.SharingTurnedOn(SharingSource.Settings),
        PhoneEvent.AppLaunched(PreviousSession.Clean),
        PhoneEvent.PerfLaunch(900),
        PhoneEvent.UsageCounts(mapOf(Counted.TabsOpened to 3L)),
        PhoneEvent.AppCrashed(CrashReport(CrashKind.Crash, CrashReason.JavaCrash, Foreground.Yes, CrashAge.UnderHour)),
        PhoneEvent.AppCrashed(CrashReport(CrashKind.Memory, CrashReason.LowMemory, Foreground.No, CrashAge.UnderDay)),
    )

    @Test
    fun backgroundMemoryReclaimsAreReportedSeparatelyAcrossAllAges() {
        val now = 1_765_584_000_000L
        val reasons = listOf(
            ApplicationExitInfo.REASON_LOW_MEMORY, ApplicationExitInfo.REASON_CRASH,
            ApplicationExitInfo.REASON_CRASH_NATIVE, ApplicationExitInfo.REASON_INITIALIZATION_FAILURE,
            ApplicationExitInfo.REASON_ANR, ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE, ApplicationExitInfo.REASON_SIGNALED,
        )
        val importance = listOf(
            ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND,
            ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE,
            ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED,
            ActivityManager.RunningAppProcessInfo.IMPORTANCE_SERVICE,
        )
        for (reason in reasons) for (level in importance) for (age in listOf(1L, 3_600_000L, 86_400_000L)) {
            val seen = ExitSeen(reason, level, now - age, mainProcess = true)
            val report = ExitReports.pick(listOf(seen), 0L, 0L, now).single()
            val event = PhoneEvent.AppCrashed(report)
            val reclaimed = reason == ApplicationExitInfo.REASON_LOW_MEMORY && level > ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE
            assertEquals(if (reclaimed) "app_background_evicted" else "app_crashed", event.name)
            assertEquals(FieldValue.Text(CrashAge.of(age).wire), event.props["ago"])
            if (reclaimed) {
                assertEquals(FieldValue.Text("low_memory"), event.props["reason"])
                assertEquals(FieldValue.Text("no"), event.props["foreground"])
            }
        }
    }

    @Test
    fun theBodyIsTheOtlpShapeThePhoneAppSends() {
        val record = TelemetrySchema.build(PhoneEvent.PerfLaunch(900), id, id, session, facts, 1_765_584_000_123L)
        val body = TelemetryWire.logsRequest(TelemetrySchema.resource(facts), listOf(record))
        assertTrue(body.startsWith("{\"resourceLogs\":[{\"resource\":{\"attributes\":[{\"key\":\"service.name\",\"value\":{\"stringValue\":\"ardia-phone\"}}"))
        assertTrue(body.contains("\"scopeLogs\":[{\"scope\":{\"name\":\"ardia.analytics\"},\"logRecords\":[{\"timeUnixNano\":\"1765584000123000000\",\"severityNumber\":9,\"severityText\":\"INFO\",\"body\":{\"stringValue\":\"perf_launch\"}"))
        assertTrue(body.contains("{\"key\":\"deployment.environment\",\"value\":{\"stringValue\":\"development\"}}"))
        assertTrue(body.contains("{\"key\":\"launch_ms\",\"value\":{\"intValue\":\"900\"}}"))
        assertTrue(body.contains("{\"key\":\"\$geoip_disable\",\"value\":{\"boolValue\":true}}"))
        assertTrue(body.contains("{\"key\":\"\$process_person_profile\",\"value\":{\"boolValue\":false}}"))
        assertTrue(body.contains("{\"key\":\"\$environment\",\"value\":{\"stringValue\":\"test\"}}"))
        assertTrue(body.endsWith("]}]}]}"))
    }

    @Test
    fun textIsEscaped() {
        val record = TelemetryRecord(id, "e\"v\\n\n\u0001", id, 1L, emptyMap())
        val body = TelemetryWire.logsRequest(emptyMap(), listOf(record))
        assertTrue(body.contains("\"e\\\"v\\\\n\\n\\u0001\""))
    }

    @Test
    fun statusesMapToTheSameOutcomesAsThePhoneApp() {
        assertEquals(PostOutcome.Sent, TelemetryWire.outcome(204))
        assertEquals(PostOutcome.Drop, TelemetryWire.outcome(400))
        assertEquals(PostOutcome.Drop, TelemetryWire.outcome(413))
        assertEquals(PostOutcome.Retry, TelemetryWire.outcome(429))
        assertEquals(PostOutcome.Retry, TelemetryWire.outcome(503))
        assertEquals(PostOutcome.Retry, TelemetryWire.outcome(0))
    }

    @Test
    fun everyFieldSentIsListedInWhatsSentAndEveryListedFieldIsSent() {
        val sent = mutableSetOf("timestamp", "event", "uuid", "distinct_id")
        sent += TelemetrySchema.resource(facts).keys
        for (event in everyEvent) {
            sent += event.name
            sent += TelemetrySchema.build(event, id, id, session, facts, 1L).properties.keys
        }
        assertEquals(sent, TelemetryWords.disclosedFields)
    }

    @Test
    fun everyEventPassesTheSchema() {
        for (event in everyEvent) assertEquals(event.name, emptyList<String>(), TelemetrySchema.problems(TelemetrySchema.build(event, id, id, session, facts, 1L)))
    }

    @Test
    fun theSchemaRefusesBadIdsAndVersions() {
        val bad = TelemetrySchema.build(PhoneEvent.PerfLaunch(1), "nope", id, session, facts.copy(appVersion = "1.0 beta"), 1L)
        assertEquals(listOf("uuid", "\$app_version"), TelemetrySchema.problems(bad))
        assertEquals("0", TelemetrySchema.appVersionOf("1.0 beta"))
        assertEquals("0.1.0", TelemetrySchema.appVersionOf("0.1.0"))
        assertEquals("15", TelemetrySchema.osVersionOf("15"))
        assertEquals("16", TelemetrySchema.osVersionOf("16 Baklava"))
        assertEquals("0", TelemetrySchema.osVersionOf("Baklava"))
    }

    @Test
    fun dailyCountsSurviveARoundTripAndIgnoreUnknownOrBadEntries() {
        val counts = DailyCounts("2026-12-13", mapOf(Counted.TabsOpened to 4L, Counted.Searches to 0L))
        assertEquals(DailyCounts("2026-12-13", mapOf(Counted.TabsOpened to 4L)), DailyCounts.parse(counts.encode()))
        assertEquals(DailyCounts("2026-12-13", mapOf(Counted.Searches to 2L)), DailyCounts.parse("day=2026-12-13;pins_to_mac=9;searches=2;tabs_opened=-1;library_opened=x"))
        assertNull(DailyCounts.parse("tabs_opened=3"))
        assertNull(DailyCounts.parse("day=yesterday"))
        assertEquals("2025-12-13", DailyCounts.utcDay(1_765_584_000_000L))
    }

    @Test
    fun countsStopAtTheCap() {
        val full = DailyCounts("2026-12-13", mapOf(Counted.TabsOpened to TelemetrySchema.MAX_COUNT))
        assertEquals(TelemetrySchema.MAX_COUNT, DailyCounts.counted(full, Counted.TabsOpened, "2026-12-13").state.counts[Counted.TabsOpened])
    }

    @Test
    fun outcomeNamesFromReadingMapToTheirCounts() {
        assertEquals(Counted.PageSummariesPinched, CountedOutcomes.pageSummaryOpened("pinch"))
        assertEquals(listOf(Counted.PageSummariesExcerpts), CountedOutcomes.pageSummarySettled("excerpts"))
        assertEquals(listOf(Counted.PageSummariesOnDevice, Counted.PageSummariesChatGPTFallbacks), CountedOutcomes.pageSummarySettled("on_device", chatGPTFellBack = true))
        assertEquals(listOf(Counted.PageSummariesFailed), CountedOutcomes.pageSummarySettled("failed", chatGPTFellBack = true))
        assertEquals(emptyList<Counted>(), CountedOutcomes.pageSummarySettled("stopped"))
        assertEquals(listOf(Counted.BrowseAnswersOnDevice), CountedOutcomes.browseForMeSettled("on_device"))
        assertEquals(listOf(Counted.BrowseAnswersNeedChatGPT), CountedOutcomes.browseForMeSettled("needs_chatgpt"))
        assertEquals(listOf(Counted.BrowseChatGPTFallbacks), CountedOutcomes.browseForMeSettled("stopped", chatGPTFellBack = true))
        assertEquals(Counted.TalkToMeRouteFailed, CountedOutcomes.talkToMe("route_failed"))
        assertNull(CountedOutcomes.talkToMe("anything"))
        assertEquals(Counted.GeminiNanoWriteFailed, CountedOutcomes.geminiNanoMissing("write_failed"))
        assertNull(CountedOutcomes.geminiNanoMissing(null))
    }

    @Test
    fun exitsAreOnlyThoseSinceSharingAndSinceLastSeenFromTheAppItself() {
        val now = 1_765_584_000_000L
        val hour = 3_600_000L
        val since = now - 48 * hour
        val exits = listOf(
            ExitSeen(ApplicationExitInfo.REASON_CRASH, ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND, now - 10 * 60_000L, mainProcess = true),
            ExitSeen(ApplicationExitInfo.REASON_ANR, ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED, now - 30 * hour, mainProcess = true),
            ExitSeen(ApplicationExitInfo.REASON_CRASH_NATIVE, ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND, now - hour, mainProcess = false),
            ExitSeen(ApplicationExitInfo.REASON_CRASH, ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND, now - 72 * hour, mainProcess = true),
            ExitSeen(ApplicationExitInfo.REASON_USER_REQUESTED, ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND, now - 2 * hour, mainProcess = true),
            ExitSeen(ApplicationExitInfo.REASON_LOW_MEMORY, ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE, now - 40 * hour, mainProcess = true),
        )
        assertEquals(
            listOf(
                CrashReport(CrashKind.Memory, CrashReason.LowMemory, Foreground.Yes, CrashAge.UnderWeek),
                CrashReport(CrashKind.Hang, CrashReason.Anr, Foreground.No, CrashAge.UnderWeek),
                CrashReport(CrashKind.Crash, CrashReason.JavaCrash, Foreground.Yes, CrashAge.UnderHour),
            ),
            ExitReports.pick(exits, lastSeenMs = 0L, sharingSinceMs = since, nowMs = now),
        )
        assertEquals(1, ExitReports.pick(exits, lastSeenMs = now - 20 * hour, sharingSinceMs = since, nowMs = now).size)
        val many = List(15) { ExitSeen(ApplicationExitInfo.REASON_CRASH, 0, now - it * 60_000L, mainProcess = true) }
        assertEquals(ExitReports.MOST_PER_LAUNCH, ExitReports.pick(many, 0L, since, now).size)
    }
}
