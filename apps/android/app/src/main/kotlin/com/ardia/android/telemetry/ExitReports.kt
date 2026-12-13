package com.ardia.android.telemetry

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build

data class ExitSeen(val reason: Int, val importance: Int, val atMs: Long, val mainProcess: Boolean)

object ExitReports {
    const val MOST_PER_LAUNCH = 10
    private const val OLDEST_MS = 7L * 24 * 60 * 60 * 1000

    fun describe(seen: ExitSeen, nowMs: Long): CrashReport? {
        val (kind, reason) = when (seen.reason) {
            ApplicationExitInfo.REASON_CRASH -> CrashKind.Crash to CrashReason.JavaCrash
            ApplicationExitInfo.REASON_CRASH_NATIVE -> CrashKind.Crash to CrashReason.NativeCrash
            ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> CrashKind.Crash to CrashReason.InitFailure
            ApplicationExitInfo.REASON_ANR -> CrashKind.Hang to CrashReason.Anr
            ApplicationExitInfo.REASON_LOW_MEMORY -> CrashKind.Memory to CrashReason.LowMemory
            ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> CrashKind.Resource to CrashReason.ExcessiveResource
            ApplicationExitInfo.REASON_SIGNALED -> CrashKind.Killed to CrashReason.Signaled
            else -> return null
        }
        val foreground = when (seen.importance) {
            ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND, ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE -> Foreground.Yes
            else -> Foreground.No
        }
        return CrashReport(kind, reason, foreground, CrashAge.of(maxOf(0L, nowMs - seen.atMs)))
    }

    fun pick(exits: List<ExitSeen>, lastSeenMs: Long, sharingSinceMs: Long, nowMs: Long): List<CrashReport> =
        exits.asSequence()
            .filter { it.mainProcess && it.atMs > lastSeenMs && it.atMs >= sharingSinceMs && nowMs - it.atMs <= OLDEST_MS }
            .sortedBy { it.atMs }
            .mapNotNull { describe(it, nowMs) }
            .toList()
            .takeLast(MOST_PER_LAUNCH)

    fun take(context: Context, store: TelemetryStore, sharingSinceMs: Long?, nowMs: Long): List<CrashReport> {
        if (sharingSinceMs == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return emptyList()
        val app = context.applicationContext ?: context
        val manager = app.getSystemService(ActivityManager::class.java) ?: return emptyList()
        val infos: List<ApplicationExitInfo> = runCatching { manager.getHistoricalProcessExitReasons(app.packageName, 0, 0) }.getOrDefault(emptyList())
        val lastSeen = synchronized(this) {
            val seenBefore = store.read(TelemetryStore.EXITS_SEEN)?.toLongOrNull() ?: 0L
            val newest = infos.maxOfOrNull { it.timestamp } ?: seenBefore
            if (newest > seenBefore) store.write(TelemetryStore.EXITS_SEEN, newest.toString())
            seenBefore
        }
        val seen = infos.map { ExitSeen(it.reason, it.importance, it.timestamp, it.processName == app.packageName) }
        return pick(seen, lastSeen, sharingSinceMs, nowMs)
    }
}
