package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.text.style.TextOverflow
import com.ardia.android.browse.Browser
import com.ardia.android.theme.MaterialType
import com.ardia.browser.PageDownload
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Spacing
import java.net.URI
import java.util.Locale

data class DownloadSummary(val fileName: String, val host: String, val size: String?) {
    val detail: String get() = listOfNotNull("From $host", size).joinToString(" · ")
}

object DownloadWords {
    const val LONGEST_NAME = 120
    const val FALLBACK_NAME = "download"
    const val UNKNOWN_HOST = "this page"
    private const val LONGEST_EXTENSION = 10
    private val units = listOf("kB", "MB", "GB", "TB")

    fun summary(download: PageDownload, locale: Locale = Locale.getDefault()): DownloadSummary =
        DownloadSummary(fileName(download.fileName), host(download.url, download.referer), size(download.contentLength, locale))

    fun fileName(raw: String?): String {
        val leaf = raw.orEmpty().substringAfterLast('/').substringAfterLast('\\')
        val clean = leaf
            .map { if (it.isWhitespace()) ' ' else it }
            .filterNot { it.isISOControl() || Character.getType(it) == Character.FORMAT.toInt() }
            .joinToString("")
            .replace(Regex("\\s+"), " ")
            .trim()
        if (clean.isEmpty()) return FALLBACK_NAME
        if (clean.length <= LONGEST_NAME) return clean
        val extension = clean.substringAfterLast('.', "").takeIf { it.isNotEmpty() && it.length <= LONGEST_EXTENSION && it != clean }
        val tail = extension?.let { "….$it" } ?: "…"
        return clean.take(LONGEST_NAME - tail.length).trimEnd() + tail
    }

    fun host(url: String?, referer: String? = null): String = hostOf(url) ?: hostOf(referer) ?: UNKNOWN_HOST

    private fun hostOf(url: String?): String? {
        val text = url?.trim().orEmpty()
        if (text.isEmpty()) return null
        val inner = if (text.startsWith("blob:", ignoreCase = true)) text.substring(5) else text
        val scheme = inner.substringBefore(':', "").lowercase()
        if (scheme != "http" && scheme != "https") return null
        val host = runCatching { URI(inner).host }.getOrNull()?.lowercase()?.trimEnd('.') ?: return null
        return host.removePrefix("www.").takeIf { it.isNotEmpty() }
    }

    fun size(bytes: Long, locale: Locale = Locale.getDefault()): String? {
        if (bytes <= 0L) return null
        if (bytes < 1000L) return if (bytes == 1L) "1 byte" else "$bytes bytes"
        var value = bytes / 1000.0
        var unit = 0
        while (value >= 999.95 && unit < units.lastIndex) {
            value /= 1000.0
            unit++
        }
        val shown = if (value < 10) String.format(locale, "%.1f", value) else String.format(locale, "%.0f", value)
        return "$shown ${units[unit]}"
    }
}

@Composable
fun DownloadConfirmHost(browser: Browser) {
    val pending by browser.downloads.pending.collectAsState()
    val download = pending ?: return
    DownloadConfirmDialog(
        summary = DownloadWords.summary(download),
        onDownload = {
            if (browser.downloads.pending.value === download && !browser.downloads.confirm(download)) browser.notice("Couldn’t start the download")
        },
        onCancel = { browser.downloads.decline(download) },
    )
}

@Composable
fun DownloadConfirmDialog(summary: DownloadSummary, onDownload: () -> Unit, onCancel: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    AlertDialog(
        onDismissRequest = onCancel,
        shape = Corners.panel,
        icon = { Symbol(ArdiaSymbols.arrowDownCircleFill, tint = scheme.primary) },
        title = { Text("Download File?", style = MaterialType.titleLarge) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(Spacing.hairline)) {
                Text(summary.fileName, style = MaterialType.titleSmall, color = scheme.onSurface, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(summary.detail, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        },
        confirmButton = { TextButton(onClick = onDownload) { Text("Download") } },
        dismissButton = { TextButton(onClick = onCancel) { Text("Cancel") } },
    )
}
