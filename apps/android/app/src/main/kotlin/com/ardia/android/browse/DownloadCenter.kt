package com.ardia.android.browse

import android.content.ContentUris
import android.content.Context
import android.net.Uri
import android.provider.MediaStore
import com.ardia.android.core.CoreStore
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.browser.DownloadOutcome
import com.ardia.browser.DownloadProgress
import com.ardia.browser.DownloadStart
import com.ardia.browser.PageDownload
import com.ardia.browser.PageEngine
import com.ardia.browser.SystemDownloads
import com.ardia.mobile.DownloadRecord
import com.ardia.mobile.DownloadState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

class DownloadCenter(
    private val context: Context,
    private val store: CoreStore,
    engine: () -> PageEngine?,
    private val scope: CoroutineScope,
) {
    private val system = SystemDownloads(context, engine)
    private val records = ConcurrentHashMap<Long, DownloadRecord>()
    private val countWindows = ConcurrentHashMap<Long, Long>()
    private val finishedFlow = MutableSharedFlow<String>(extraBufferCapacity = 4)
    val finished = finishedFlow.asSharedFlow()

    val active: StateFlow<List<DownloadProgress>> = system.active

    private val asking = PendingDownloads()
    val pending: StateFlow<PageDownload?> = asking.head

    fun ask(download: PageDownload): Boolean = asking.offer(download)

    fun confirm(download: PageDownload): Boolean = asking.takeIfHead(download)?.let(::start) ?: false

    fun decline(download: PageDownload): Boolean = asking.decline(download)

    fun forgetPrivate() {
        asking.dropWhere { it.isPrivate }
    }

    init {
        scope.launch {
            system.identifiedOutcomes.collect { identified ->
                val record = records.remove(identified.id) ?: return@collect
                val outcome = identified.outcome
                val done = when (outcome) {
                    is DownloadOutcome.Finished -> record.copy(fileName = outcome.fileName, state = DownloadState.FINISHED, finishedMs = System.currentTimeMillis(), receivedBytes = maxOf(record.receivedBytes, record.expectedBytes ?: 0L))
                    is DownloadOutcome.Failed -> record.copy(state = DownloadState.FAILED, failure = outcome.reason.name, finishedMs = System.currentTimeMillis())
                }
                if (!outcome.isPrivate) put(done)
                val opened = countWindows.remove(identified.id)
                if (!outcome.isPrivate) NativeTelemetry.countIn(if (outcome is DownloadOutcome.Finished) Counted.DownloadsSaved else Counted.DownloadsFailed, opened)
                if (outcome is DownloadOutcome.Finished) finishedFlow.tryEmit(outcome.fileName)
            }
        }
        scope.launch {
            system.active.collect { list ->
                list.forEach { progress ->
                    val record = records[progress.id] ?: return@forEach
                    records[progress.id] = record.copy(receivedBytes = progress.bytes, expectedBytes = progress.total ?: record.expectedBytes)
                }
            }
        }
    }

    fun start(download: PageDownload): Boolean {
        val started = system.start(download)
        if (started !is DownloadStart.Started) return false
        val record = DownloadRecord(
            id = UUID.randomUUID().toString(),
            sourceUrl = download.url,
            fileName = download.fileName,
            mimeType = download.mimeType,
            expectedBytes = download.contentLength.takeIf { it > 0 },
            receivedBytes = 0L,
            state = DownloadState.RUNNING,
            failure = null,
            startedMs = System.currentTimeMillis(),
            finishedMs = null,
        )
        records[started.id] = record
        if (!download.isPrivate) NativeTelemetry.window()?.let { countWindows[started.id] = it }
        if (!download.isPrivate) put(record)
        return true
    }

    fun cancel(id: Long) {
        val opened = countWindows.remove(id)
        system.cancel(id)
        NativeTelemetry.countIn(Counted.DownloadsCancelled, opened)
    }

    private fun put(record: DownloadRecord) {
        scope.launch { runCatching { store.downloads.put(record) } }
    }

    fun locate(fileName: String): Uri? {
        val collection = MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        return runCatching {
            context.contentResolver.query(
                collection,
                arrayOf(MediaStore.MediaColumns._ID),
                "${MediaStore.MediaColumns.DISPLAY_NAME} = ?",
                arrayOf(fileName),
                "${MediaStore.MediaColumns.DATE_ADDED} DESC",
            )?.use { cursor -> if (cursor.moveToFirst()) ContentUris.withAppendedId(collection, cursor.getLong(0)) else null }
        }.getOrNull()
    }
}

class PendingDownloads(private val most: Int = MOST_WAITING) {
    private val waiting = ArrayDeque<PageDownload>()
    private val headState = MutableStateFlow<PageDownload?>(null)
    val head: StateFlow<PageDownload?> = headState.asStateFlow()

    val size: Int @Synchronized get() = waiting.size

    fun offer(download: PageDownload): Boolean {
        val accepted = synchronized(this) {
            val fits = waiting.size < most && waiting.none { it.url == download.url && it.isPrivate == download.isPrivate }
            if (fits) {
                waiting.addLast(download)
                headState.value = waiting.first()
            }
            fits
        }
        if (!accepted) download.source?.release()
        return accepted
    }

    @Synchronized
    fun take(): PageDownload? {
        val first = waiting.removeFirstOrNull()
        headState.value = waiting.firstOrNull()
        return first
    }

    @Synchronized
    fun takeIfHead(download: PageDownload): PageDownload? {
        if (waiting.firstOrNull() !== download) return null
        return take()
    }

    fun decline(download: PageDownload): Boolean {
        val declined = takeIfHead(download) ?: return false
        declined.source?.release()
        return true
    }

    fun dropWhere(drop: (PageDownload) -> Boolean) {
        val dropped = synchronized(this) {
            val (gone, staying) = waiting.partition(drop)
            waiting.clear()
            waiting.addAll(staying)
            headState.value = waiting.firstOrNull()
            gone
        }
        dropped.forEach { it.source?.release() }
    }

    companion object {
        const val MOST_WAITING = 8
    }
}
