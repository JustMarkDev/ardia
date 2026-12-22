package com.ardia.sync

import com.ardia.browser.SystemTrust
import com.ardia.sync.core.Base32
import com.ardia.sync.core.SyncReadTimedOut
import com.ardia.sync.core.SyncStorageUnavailable
import java.io.IOException
import java.io.InterruptedIOException
import java.time.Instant
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.concurrent.TimeUnit
import kotlin.random.Random
import kotlin.time.Duration.Companion.nanoseconds
import okhttp3.Call
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okio.Buffer
import okio.BufferedSink
import org.json.JSONObject

internal class DriveAccessRequired : SyncStorageUnavailable("Reconnect Google Drive to keep syncing.")

internal class GoogleDriveClient(
    private val token: () -> String,
    private val refused: (Int, String) -> Unit = { _, _ -> },
    private val origin: HttpUrl = "https://www.googleapis.com/".toHttpUrl(),
    private val clock: () -> Long = System::currentTimeMillis,
    private val jitter: (Long) -> Long = { Random.nextLong(it / 2, it + 1) },
    private val nanoTime: () -> Long = System::nanoTime,
    private val cachedToken: () -> String? = { null },
) {
    data class Entry(val id: String, val name: String, val size: Long, val modifiedAt: Long)

    private data class Reply(val status: Int, val bytes: ByteArray, val retryAfter: String?)

    @Volatile private var active: Call? = null
    @Volatile private var cancelled = false
    private var deadline = nanoTime() + CYCLE_BUDGET
    private var recoveryDeadline: Long? = null
    private var recoveryTimeLeft = RECOVERY_BUDGET
    private var retryAt = 0L
    private var rateFailures = 0

    fun resume() {
        cancelled = false
        deadline = nanoTime() + CYCLE_BUDGET
        recoveryTimeLeft = RECOVERY_BUDGET
    }

    val isCancelled: Boolean get() = cancelled

    fun cancel() {
        cancelled = true
        active?.cancel()
    }

    fun <T> recoveryRead(read: () -> T): T {
        val start = nanoTime()
        val budget = minOf(recoveryTimeLeft, deadline - start - RECOVERY_HEADROOM)
        if (budget <= 0L) throw recoveryTimeout()
        recoveryDeadline = start + budget
        try {
            return read()
        } finally {
            recoveryTimeLeft -= nanoTime() - start
            recoveryDeadline = null
        }
    }

    fun hasReadTime(): Boolean {
        val now = nanoTime()
        return deadline - now > TimeUnit.SECONDS.toNanos(13) &&
            (recoveryDeadline?.let { it - now > 0 } ?: true)
    }

    fun accountId(): String {
        val reply = json(request(endpoint("drive/v3/about", "fields" to "user(permissionId)")))
        val id = reply.optJSONObject("user")?.optString("permissionId").orEmpty()
        if (!validId(id)) throw SyncStorageUnavailable("Google Drive didn't identify the account.")
        return id
    }

    fun list(name: String, prefix: Boolean): List<Entry> {
        val entries = linkedMapOf<String, Entry>()
        val tokens = hashSetOf<String>()
        var page: String? = null
        do {
            val comparison = if (prefix) "contains" else "="
            val url = endpoint(
                "drive/v3/files",
                "spaces" to "appDataFolder",
                "q" to "trashed = false and 'appDataFolder' in parents and name $comparison '$name'",
                "fields" to "nextPageToken,incompleteSearch,files(id,name,size,modifiedTime,mimeType)",
                "pageSize" to "1000",
            ).newBuilder().apply { page?.let { addQueryParameter("pageToken", it) } }.build()
            val result = json(request(url))
            if (result.optBoolean("incompleteSearch")) throw invalidListing()
            val files = result.optJSONArray("files") ?: throw invalidListing()
            for (index in 0 until files.length()) {
                val file = files.optJSONObject(index) ?: throw invalidListing()
                val listedName = file.optString("name")
                if (!(if (prefix) listedName.startsWith(name) else listedName == name) || !validName(listedName)) continue
                if (file.optString("mimeType") != MEDIA_TYPE) continue
                val id = file.optString("id")
                val size = file.optString("size").toLongOrNull() ?: throw invalidListing()
                val modified = runCatching { Instant.parse(file.optString("modifiedTime")).toEpochMilli() }.getOrNull()
                    ?.takeIf { it >= 0 } ?: throw invalidListing()
                if (!validId(id) || size < 0) throw invalidListing()
                val entry = Entry(id, listedName, size, modified)
                val existing = entries.putIfAbsent(id, entry)
                if (existing != null && existing != entry) throw invalidListing()
            }
            page = result.optString("nextPageToken").ifEmpty { null }
            if (page != null && (page.length > 4096 || tokens.size >= 256 || !tokens.add(page))) throw invalidListing()
        } while (page != null)
        return entries.values.sortedBy(Entry::id)
    }

    fun download(entry: Entry): ByteArray? {
        if (entry.size !in 1..MAX_MEDIA_BYTES.toLong()) return null
        val reply = request(endpoint("drive/v3/files/${entry.id}", "alt" to "media"), cap = entry.size.toInt(), media = true)
        return reply.bytes.takeIf { reply.status == 200 && it.size.toLong() == entry.size }
    }

    fun create(name: String, data: ByteArray, beforePublish: () -> Unit = {}) {
        require(validName(name))
        if (data.size > MAX_MEDIA_BYTES) throw SyncStorageUnavailable("This sync file is too large for Google Drive sync.")
        val generated = json(request(endpoint("drive/v3/files/generateIds", "count" to "1", "space" to "appDataFolder")))
        val id = generated.optJSONArray("ids")?.optString(0).orEmpty()
        if (!validId(id)) throw SyncStorageUnavailable("Google Drive didn't assign a file ID.")
        val metadata = JSONObject()
            .put("id", id)
            .put("name", name)
            .put("parents", org.json.JSONArray(listOf("appDataFolder")))
            .put("mimeType", MEDIA_TYPE)
        val multipart = MultipartBody.Builder().setType("multipart/related".toMediaType())
            .addPart(metadata.toString().toRequestBody("application/json; charset=UTF-8".toMediaType()))
            .addPart(data.toRequestBody(MEDIA_TYPE.toMediaType()))
            .build()
        val body = object : RequestBody() {
            override fun contentType() = multipart.contentType()
            override fun contentLength() = multipart.contentLength()
            override fun writeTo(sink: BufferedSink) = multipart.writeTo(sink)
            override fun isOneShot(): Boolean = true
        }
        val upload = endpoint("upload/drive/v3/files", "uploadType" to "multipart", "fields" to "id")
        val response = try {
            request(upload, allowed = setOf(409), retryNetwork = true, beforeAttempt = { retry ->
                try {
                    beforePublish()
                } catch (expired: RuntimeException) {
                    if (!retry) throw expired
                    throw SyncStorageUnavailable("Google Drive couldn't retry the sync upload before it expired.")
                }
            }) { post(body) }
        } catch (problem: DriveAccessRequired) {
            throw problem
        } catch (problem: SyncStorageUnavailable) {
            confirm(id, name, data)
            return
        }
        if (response.status == 409 || json(response).optString("id") != id) confirm(id, name, data)
    }

    private fun confirm(id: String, name: String, data: ByteArray) {
        val existing = json(request(endpoint("drive/v3/files/$id", "fields" to "id,name,size,mimeType,md5Checksum")))
        val hash = java.security.MessageDigest.getInstance("MD5").digest(data).joinToString("") { "%02x".format(it) }
        if (existing.optString("id") != id || existing.optString("name") != name ||
            existing.optString("mimeType") != MEDIA_TYPE || existing.optString("size").toLongOrNull() != data.size.toLong() ||
            existing.optString("md5Checksum") != hash
        ) throw SyncStorageUnavailable("Google Drive couldn't confirm the sync file was saved.")
    }


    fun delete(entry: Entry) {
        request(endpoint("drive/v3/files/${entry.id}"), allowed = setOf(404), retryNetwork = true) { delete() }
    }

    private fun endpoint(path: String, vararg params: Pair<String, String>): HttpUrl =
        origin.newBuilder().addPathSegments(path).apply { params.forEach { (key, value) -> addQueryParameter(key, value) } }.build()

    private fun request(
        url: HttpUrl,
        cap: Int = MAX_METADATA_BYTES,
        allowed: Set<Int> = emptySet(),
        media: Boolean = false,
        retryNetwork: Boolean = false,
        beforeAttempt: (Boolean) -> Unit = {},
        configure: Request.Builder.() -> Unit = {},
    ): Reply {
        check(url.host == origin.host && url.port == origin.port && url.scheme == origin.scheme)
        if (clock() < retryAt) throw rateLimited()
        val recoveryLimit = recoveryDeadline
        val bearer = if (recoveryLimit == null) token() else {
            if (recoveryLimit - nanoTime() < TimeUnit.MILLISECONDS.toNanos(1)) throw recoveryTimeout()
            cachedToken() ?: throw recoveryTimeout()
        }
        if (bearer.isEmpty() || bearer.length > 8192 || bearer.any { it !in '!'..'~' }) throw DriveAccessRequired()
        val request = Request.Builder().url(url).header("Authorization", "Bearer $bearer").apply(configure).build()
        var attempt = 0
        while (true) {
            beforeAttempt(attempt > 0)
            val reply = try {
                execute(request, cap, media)
            } catch (error: IOException) {
                if (error is SyncStorageUnavailable) throw error
                if (retryNetwork && attempt++ == 0 && !cancelled) continue
                if (error is InterruptedIOException) throw SyncReadTimedOut("Google Drive is unavailable.")
                throw SyncStorageUnavailable("Google Drive is unavailable.")
            }
            val reasons = if (reply.status == 403) errorReasons(reply.bytes) else emptySet()
            if (reply.status == 429 || reasons.any { it in RATE_REASONS }) {
                recordBackoff(reply.retryAfter)
                throw rateLimited()
            }
            if (reasons.any { it in QUOTA_REASONS }) throw SyncStorageUnavailable("Google Drive’s storage or daily quota was reached.")
            if (reply.status == 401 || reply.status == 403) {
                refused(reply.status, bearer)
                throw DriveAccessRequired()
            }
            if (reply.status in 200..299 || reply.status in allowed || media && reply.status == 404) {
                rateFailures = 0
                retryAt = 0
                return reply
            }
            if (reply.status >= 500 && retryNetwork && attempt++ == 0) continue
            throw SyncStorageUnavailable("Google Drive is unavailable.")
        }
    }

    private fun recoveryTimeout() = SyncReadTimedOut("Google Drive recovery is deferred.")

    private fun execute(request: Request, cap: Int, media: Boolean): Reply {
        if (cancelled) throw SyncStorageUnavailable("Google Drive sync was interrupted.")
        val left = ((recoveryDeadline ?: deadline) - nanoTime()).nanoseconds.inWholeMilliseconds
        if (left <= 0L) throw SyncReadTimedOut("Google Drive took too long to respond.")
        val call = HTTP.newCall(request)
        call.timeout().timeout(minOf(12_000L, left), TimeUnit.MILLISECONDS)
        active = call
        try {
            if (cancelled) call.cancel()
            return call.execute().use { answer ->
                val successfulMedia = media && answer.code == 200
                val limit = if (answer.isSuccessful) cap else MAX_ERROR_BYTES
                val bytes = try {
                    answer.body?.let { body ->
                        if (body.contentLength() > limit) throw InvalidBody()
                        val source = body.source()
                        val buffer = Buffer()
                        while (buffer.size <= limit && source.read(buffer, limit + 1L - buffer.size) != -1L) {
                            if (buffer.size > limit) throw InvalidBody()
                        }
                        buffer.readByteArray()
                    } ?: byteArrayOf()
                } catch (error: InvalidBody) {
                    if (successfulMedia || !answer.isSuccessful) byteArrayOf() else throw invalidListing()
                }
                Reply(answer.code, bytes, answer.header("Retry-After"))
            }
        } finally {
            active = null
        }
    }

    private fun recordBackoff(retryAfter: String?) {
        val now = clock()
        val hinted = retryAfter?.trim()?.let { header ->
            header.toLongOrNull()?.coerceIn(0, Long.MAX_VALUE / 1000)?.times(1000)
                ?: runCatching { ZonedDateTime.parse(header, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli() - now }.getOrNull()
        } ?: 0L
        val delay = maxOf(jitter(1000L shl rateFailures.coerceAtMost(6)), hinted.coerceAtMost(TimeUnit.DAYS.toMillis(1)))
        rateFailures = (rateFailures + 1).coerceAtMost(7)
        retryAt = now + delay.coerceAtMost(Long.MAX_VALUE - now)
    }

    private fun json(reply: Reply): JSONObject = try {
        JSONObject(reply.bytes.toString(Charsets.UTF_8))
    } catch (error: org.json.JSONException) {
        throw invalidListing()
    }

    private class InvalidBody : IOException()

    companion object {
        const val PREFIX = "ardia-sync-v1."
        const val ROOT = "${PREFIX}root."
        const val MAX_MEDIA_BYTES = 4_000_000
        private val CYCLE_BUDGET = TimeUnit.SECONDS.toNanos(24)
        private val RECOVERY_BUDGET = TimeUnit.SECONDS.toNanos(4)
        private val RECOVERY_HEADROOM = TimeUnit.SECONDS.toNanos(14)
        private val RATE_REASONS = setOf("rateLimitExceeded", "userRateLimitExceeded")
        private val QUOTA_REASONS = setOf("storageQuotaExceeded", "dailyLimitExceeded", "activeItemCreationLimitExceeded")
        private const val MAX_METADATA_BYTES = 4 * 1024 * 1024
        private const val MAX_ERROR_BYTES = 32 * 1024
        private const val MEDIA_TYPE = "application/octet-stream"

        private val HTTP: OkHttpClient by lazy {
            SystemTrust.client()
                .connectTimeout(5, TimeUnit.SECONDS)
                .callTimeout(12, TimeUnit.SECONDS)
                .followRedirects(false)
                .followSslRedirects(false)
                .retryOnConnectionFailure(false)
                .build()
        }

        fun validId(id: String): Boolean =
            id.length in 1..256 && id.all { it in '0'..'9' || it in 'a'..'z' || it in 'A'..'Z' || it == '_' || it == '-' }

        fun validName(name: String): Boolean {
            if (!name.startsWith(PREFIX)) return false
            val parts = name.removePrefix(PREFIX).split('.')
            return when (parts.size) {
                3 -> if (parts[0] == "root") Base32.isTag(parts[1]) && parts[2] in setOf("chain", "deleted")
                else Base32.isTag(parts[0]) && Base32.isTag(parts[1]) && parts[2] == "scope"
                4 -> parts.take(3).all(Base32::isTag) && parts[3] == "nns"
                else -> false
            }
        }

        private fun errorReasons(bytes: ByteArray): Set<String> = runCatching {
            val reasons = JSONObject(bytes.toString(Charsets.UTF_8)).optJSONObject("error")?.optJSONArray("errors")
            if (reasons == null) emptySet()
            else (0 until reasons.length()).mapNotNull { reasons.optJSONObject(it)?.optString("reason") }.toSet()
        }.getOrDefault(emptySet())

        private fun invalidListing() = SyncStorageUnavailable("Google Drive returned an incomplete sync response.")
        private fun rateLimited() = SyncStorageUnavailable("Google Drive is limiting sync requests.")
    }
}
