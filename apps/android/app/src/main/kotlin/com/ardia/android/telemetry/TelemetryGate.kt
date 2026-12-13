package com.ardia.android.telemetry

import java.util.Collections
import java.util.IdentityHashMap

interface PostCall {
    fun await(): Int

    fun cancel()
}

fun interface Poster {
    fun start(body: String): PostCall
}

fun interface Cancellable {
    fun cancel()
}

interface TelemetryScheduler {
    fun schedule(delayMs: Long, run: () -> Unit): Cancellable

    fun execute(run: () -> Unit)
}

class TelemetryGate(
    private val store: TelemetryStore,
    private val poster: Poster,
    private val scheduler: TelemetryScheduler,
    private val canPost: () -> Boolean,
    private val newId: () -> String,
    private val device: () -> DeviceFacts,
    private val now: () -> Long,
    private val onChange: (Boolean) -> Unit = {},
) {
    private val lock = Any()
    private var sharing = false
    private var installId: String? = null
    private var sessionId: String? = null
    private val queue = ArrayList<TelemetryRecord>()
    private var generation = 0L
    private var timer: Cancellable? = null
    private var flushing = false
    private var failures = 0
    private var inflight: PostCall? = null

    fun load(settingOn: Boolean) {
        val changed = synchronized(lock) {
            val stored = store.read(TelemetryStore.INSTALL_ID)
            installId = stored?.takeIf { TelemetrySchema.isInstallId(it) }
            if (!settingOn) {
                sharing = false
                wipeLocked()
                return@synchronized false
            }
            val id = installId ?: newId().also { store.write(TelemetryStore.INSTALL_ID, it) }
            installId = id
            if (store.read(TelemetryStore.SHARING_SINCE) == null) store.write(TelemetryStore.SHARING_SINCE, now().toString())
            sharing = true
            true
        }
        onChange(changed)
    }

    fun isSharing(): Boolean = synchronized(lock) { sharing && installId != null }

    fun sharingSince(): Long? = synchronized(lock) {
        if (!sharing) null else store.read(TelemetryStore.SHARING_SINCE)?.toLongOrNull()?.takeIf { it > 0L }
    }

    fun setSharing(on: Boolean, source: SharingSource): Boolean {
        synchronized(lock) {
            if (on == (sharing && installId != null)) return false
            generation++
            failures = 0
            if (!on) {
                sharing = false
                inflight?.cancel()
                inflight = null
                queue.clear()
                timer?.cancel()
                timer = null
                wipeLocked()
            } else {
                val id = installId ?: newId()
                installId = id
                store.write(TelemetryStore.INSTALL_ID, id)
                store.write(TelemetryStore.SHARING_SINCE, now().toString())
                sharing = true
                captureLocked(PhoneEvent.SharingTurnedOn(source))
            }
        }
        onChange(on)
        return true
    }

    fun capture(event: PhoneEvent) {
        synchronized(lock) { captureLocked(event) }
    }

    fun capturingWindow(): (PhoneEvent) -> Unit {
        val opened = synchronized(lock) { if (sharing) generation else null }
        return { event ->
            synchronized(lock) {
                if (opened != null && opened == generation) captureLocked(event)
            }
        }
    }

    fun count(field: Counted) {
        synchronized(lock) { countLocked(field) }
    }

    fun window(): Long? = synchronized(lock) { if (sharing) generation else null }

    fun countIn(window: Long?, field: Counted, by: Long = 1L) {
        synchronized(lock) {
            if (window != null && window == generation) countLocked(field, by)
        }
    }

    fun countingWindow(excluded: () -> Boolean = { false }): (Counted) -> Unit {
        val opened = synchronized(lock) { if (sharing && !excluded()) generation else null }
        return { field ->
            synchronized(lock) {
                if (opened != null && opened == generation && !excluded()) countLocked(field)
            }
        }
    }

    fun rollDaily() {
        synchronized(lock) {
            if (!sharing) return
            val step = DailyCounts.rollOver(DailyCounts.parse(store.read(TelemetryStore.DAILY)), DailyCounts.utcDay(now()))
            store.write(TelemetryStore.DAILY, step.state.encode())
            step.due?.let { captureLocked(PhoneEvent.UsageCounts(it.counts)) }
        }
    }

    fun markSession(active: Boolean) {
        synchronized(lock) {
            store.write(TelemetryStore.SESSION, if (!sharing) null else if (active) "open" else "closed")
        }
    }

    fun previousSession(): PreviousSession = when (store.read(TelemetryStore.SESSION)) {
        null -> PreviousSession.None
        "closed" -> PreviousSession.Clean
        "open" -> PreviousSession.Unclean
        else -> PreviousSession.Unknown
    }

    fun pending(): Int = synchronized(lock) { queue.size }

    fun flushNow() {
        scheduler.execute { flush() }
    }

    private fun wipeLocked() {
        store.write(TelemetryStore.DAILY, null)
        store.write(TelemetryStore.SESSION, null)
        store.write(TelemetryStore.SHARING_SINCE, null)
        store.write(TelemetryStore.EXITS_SEEN, null)
    }

    private fun countLocked(field: Counted, by: Long = 1L) {
        if (!sharing || by <= 0L) return
        val step = DailyCounts.counted(DailyCounts.parse(store.read(TelemetryStore.DAILY)), field, DailyCounts.utcDay(now()), by)
        store.write(TelemetryStore.DAILY, step.state.encode())
        step.due?.let { captureLocked(PhoneEvent.UsageCounts(it.counts)) }
    }

    private fun captureLocked(event: PhoneEvent) {
        if (!sharing) return
        val id = installId ?: return
        val session = sessionId ?: newId().also { sessionId = it }
        val record = TelemetrySchema.build(event, newId(), id, session, device(), now())
        if (TelemetrySchema.problems(record).isNotEmpty()) return
        queue += record
        if (queue.size > MAX_QUEUED) queue.subList(0, queue.size - MAX_QUEUED).clear()
        scheduleLocked(FLUSH_DELAY_MS)
    }

    private fun scheduleLocked(delayMs: Long) {
        if (!sharing || timer != null) return
        timer = scheduler.schedule(delayMs) {
            synchronized(lock) { timer = null }
            flush()
        }
    }

    private fun flush() {
        val gen = synchronized(lock) {
            if (!sharing || flushing || queue.isEmpty() || !canPost()) return
            flushing = true
            generation
        }
        try {
            while (true) {
                val batch: List<TelemetryRecord>
                val call: PostCall
                synchronized(lock) {
                    if (gen != generation || queue.isEmpty()) return
                    batch = queue.take(BATCH_SIZE)
                    call = poster.start(TelemetryWire.logsRequest(TelemetrySchema.resource(device()), batch))
                    inflight = call
                }
                val status = try {
                    call.await()
                } catch (error: Exception) {
                    0
                }
                synchronized(lock) {
                    if (inflight === call) inflight = null
                    if (gen != generation) return
                    if (TelemetryWire.outcome(status) == PostOutcome.Retry) {
                        failures++
                        scheduleLocked(minOf(MAX_BACKOFF_MS, FLUSH_DELAY_MS shl minOf(failures - 1, 10)))
                        return
                    }
                    failures = 0
                    val sent = Collections.newSetFromMap(IdentityHashMap<TelemetryRecord, Boolean>()).apply { addAll(batch) }
                    queue.removeAll { it in sent }
                }
            }
        } finally {
            synchronized(lock) { flushing = false }
        }
    }

    companion object {
        const val MAX_QUEUED = 500
        const val BATCH_SIZE = 100
        const val FLUSH_DELAY_MS = 30_000L
        const val MAX_BACKOFF_MS = 30 * 60_000L
    }
}
