package com.ardia.talk

import java.io.ByteArrayInputStream
import java.io.FilterInputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL

object TalkVoiceHttp : TalkVoiceDownload.Transport {
    private const val TIMEOUT_MILLIS = 30_000
    private const val MAX_URL = 4096

    override fun get(url: String): TalkVoiceDownload.Response {
        val checked = validatedUrl(url)
        val connection = (checked.openConnection() as? HttpURLConnection)
            ?: throw IllegalArgumentException("only http and https addresses are allowed")
        try {
            connection.instanceFollowRedirects = false
            connection.allowUserInteraction = false
            connection.requestMethod = "GET"
            connection.connectTimeout = TIMEOUT_MILLIS
            connection.readTimeout = TIMEOUT_MILLIS
            connection.useCaches = false
            connection.setRequestProperty("Accept-Encoding", "identity")
            connection.setRequestProperty("Connection", "close")
            connection.setRequestProperty("User-Agent", "Ardia")
            val status = connection.responseCode
            if (status < 0) throw IOException("invalid HTTP response")
            val length = connection.contentLengthLong.takeIf { it >= 0 }
            val stream = if (status in 200..299) {
                connection.inputStream
            } else {
                connection.errorStream ?: ByteArrayInputStream(ByteArray(0))
            }
            val body = object : FilterInputStream(stream) {
                override fun close() {
                    try {
                        runCatching { super.close() }
                    } finally {
                        runCatching { connection.disconnect() }
                    }
                }
            }
            return TalkVoiceDownload.Response(status, connection.getHeaderField("Location"), length, body)
        } catch (failure: Throwable) {
            runCatching { connection.disconnect() }
            throw failure
        }
    }

    internal fun validatedUrl(url: String): URL {
        if (url.isEmpty() || url.length > MAX_URL || url.any { it.code < 0x20 || it.code == 0x7f }) {
            throw IllegalArgumentException("unusable voice address")
        }
        val uri = runCatching { URI(url) }.getOrNull() ?: throw IllegalArgumentException("malformed voice address")
        val scheme = uri.scheme?.lowercase()
        if (scheme != "https" && scheme != "http") {
            throw IllegalArgumentException("unsupported voice address scheme")
        }
        if (uri.rawUserInfo != null || uri.host.isNullOrEmpty() || (uri.port != -1 && uri.port !in 1..65535)) {
            throw IllegalArgumentException("voice address must name a host without a login")
        }
        return URL(uri.toASCIIString())
    }
}
