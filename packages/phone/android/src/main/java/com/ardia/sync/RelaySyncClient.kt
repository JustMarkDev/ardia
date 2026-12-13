package com.ardia.sync

import com.ardia.sync.core.SyncStorageUnavailable
import java.io.IOException
import java.util.Base64
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject

internal class RelaySyncClient(
    baseUrl: String,
    val chainTag: String,
    val deviceId: String,
    private val deviceSeed: ByteArray,
    private val clock: () -> Long = System::currentTimeMillis,
    private val client: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(5, TimeUnit.SECONDS)
        .readTimeout(15, TimeUnit.SECONDS)
        .writeTimeout(15, TimeUnit.SECONDS)
        .pingInterval(25, TimeUnit.SECONDS)
        .build(),
) {
    @Volatile var relayUrl: String = normalizeBaseUrl(baseUrl)
        private set
    @Volatile var logEpoch: Long? = null
        private set
    @Volatile var keyEpoch: Long = 1L
        private set
    private val clientSeqs = ConcurrentHashMap<String, Long>()
    private val scopeCursors = ConcurrentHashMap<String, Long>()
    private val inlineCache = ConcurrentHashMap<String, ByteArray>()
    private val cancelled = AtomicBoolean(false)
    @Volatile private var activeSocket: WebSocket? = null

    data class PulledItem(val fileId: String, val bytes: ByteArray)

    data class PullBatch(val items: List<PulledItem>, val present: List<String>)

    fun publicKeyB64(): String = RelayEd25519.base64Url(RelayEd25519.publicKey(deviceSeed))

    fun resume() {
        cancelled.set(false)
    }

    fun cancel() {
        cancelled.set(true)
        closeStream()
    }

    fun bootstrap(recoverySeed: ByteArray) {
        val recoveryPub = RelayEd25519.base64Url(RelayEd25519.publicKey(recoverySeed))
        val body = JSONObject()
            .put("device_id", deviceId)
            .put("ed25519_pub", publicKeyB64())
            .put("recovery_pub", recoveryPub)
            .toString()
            .toByteArray()
        val path = "/v1/chains/$chainTag/bootstrap"
        val (status, _) = signedRequest("POST", path, "", body)
        if (status !in 200..299) throw SyncStorageUnavailable("Relay bootstrap failed ($status).")
    }

    fun recover(recoverySeed: ByteArray) {
        val body = JSONObject()
            .put("device_id", deviceId)
            .put("ed25519_pub", publicKeyB64())
            .toString()
            .toByteArray()
        val path = "/v1/chains/$chainTag/recover"
        val (status, _) = signedRequest("POST", path, "", body, signingSeed = recoverySeed)
        if (status !in 200..299) throw SyncStorageUnavailable("Relay recovery failed ($status).")
    }

    fun hello(): JSONObject {
        val path = "/v1/chains/$chainTag/hello"
        val (status, body) = signedRequest("GET", path, "", ByteArray(0))
        if (status == 404) throw RelayChainMissing()
        if (status !in 200..299) throw SyncStorageUnavailable("Relay hello failed ($status).")
        val json = JSONObject(String(body))
        val newEpoch = json.optLong("log_epoch", 1L)
        if (logEpoch != null && logEpoch != newEpoch) scopeCursors.clear()
        logEpoch = newEpoch
        keyEpoch = json.optLong("key_epoch", 1L)
        val advertised = json.optString("relay_url", "")
        if (isAllowedRelayUrl(advertised)) relayUrl = advertised.trimEnd('/')
        val scopes = json.optJSONObject("scopes")
        if (scopes != null) {
            val keys = scopes.keys()
            while (keys.hasNext()) {
                val tag = keys.next()
                val head = scopes.optJSONObject(tag) ?: continue
                val hi = head.optLong("device_highest_seq", 0L)
                clientSeqs.compute(tag) { _, prev -> maxOf(prev ?: 0L, hi) }
            }
        }
        return json
    }

    fun push(scopeTag: String, fileId: String, sealed: ByteArray) {
        val seq = clientSeqs.compute(scopeTag) { _, prev -> (prev ?: 0L) + 1L } ?: 1L
        val cursor = scopeCursors[scopeTag]
        val sha = RelayEd25519.sha256Hex(sealed)
        val extra = mutableMapOf(
            "x-ardia-file-id" to fileId,
            "x-ardia-client-seq" to seq.toString(),
            "x-ardia-key-epoch" to keyEpoch.toString(),
            "x-ardia-sha256" to sha,
        )
        if (cursor != null) extra["x-ardia-cursor-seq"] = cursor.toString()
        val path = "/v1/chains/$chainTag/scopes/$scopeTag/ops"
        val (status, body) = signedRequest("POST", path, "", sealed, extra)
        if (status in 200..299) {
            val json = JSONObject(String(body))
            val serverSeq = json.optLong("server_seq", 0L)
            scopeCursors.compute(scopeTag) { _, prev -> maxOf(prev ?: 0L, serverSeq) }
            return
        }
        if (status == 409) {
            val err = runCatching { JSONObject(String(body)) }.getOrNull()
            if (err?.optString("error") == "seq_reused") {
                clientSeqs[scopeTag] = err.optLong("highest_seq", seq)
            }
        }
        if (status == 404) throw RelayChainMissing()
        throw SyncStorageUnavailable("Relay push failed ($status).")
    }

    fun pull(scopeTag: String, skipIds: Set<String> = emptySet()): PullBatch {
        var since = 0L
        var epoch = logEpoch
        val items = ArrayList<PulledItem>()
        val present = ArrayList<String>()
        val path = "/v1/chains/$chainTag/scopes/$scopeTag/ops"
        while (!cancelled.get()) {
            val query = if (epoch != null) "since=$since&epoch=$epoch&limit=200" else "since=$since&limit=200"
            val (status, body) = signedRequest("GET", path, query, ByteArray(0))
            if (status == 409) {
                val err = JSONObject(String(body))
                when (err.optString("error")) {
                    "epoch_changed" -> {
                        val next = err.optLong("log_epoch", 1L)
                        logEpoch = next
                        scopeCursors.remove(scopeTag)
                        epoch = next
                        since = 0L
                        items.clear()
                        present.clear()
                        continue
                    }
                    "catch_up_required" -> {
                        val snapId = err.optString("snapshot_id", "")
                        if (snapId.isNotEmpty()) {
                            present.add(snapId)
                            if (snapId !in skipIds) items.add(PulledItem(snapId, getBlob(scopeTag, snapId)))
                        }
                        since = err.optLong("floor_seq", since)
                        continue
                    }
                }
            }
            if (status == 404) throw RelayChainMissing()
            if (status !in 200..299) throw SyncStorageUnavailable("Relay pull failed ($status).")
            val json = JSONObject(String(body))
            logEpoch = json.optLong("log_epoch", 1L)
            val snapId = json.optString("snapshot_id", "")
            if (snapId.isNotEmpty()) {
                present.add(snapId)
                if (snapId !in skipIds && items.none { it.fileId == snapId }) {
                    items.add(PulledItem(snapId, getBlob(scopeTag, snapId)))
                }
            }
            val ops = json.optJSONArray("ops")
            if (ops != null) {
                for (i in 0 until ops.length()) {
                    val op = ops.getJSONObject(i)
                    val fid = op.getString("file_id")
                    present.add(fid)
                    since = maxOf(since, op.optLong("server_seq", since))
                    if (fid in skipIds) continue
                    val cached = inlineCache.remove("$scopeTag/$fid")
                    val bytes = when {
                        cached != null -> cached
                        op.has("inline_b64") && !op.isNull("inline_b64") ->
                            Base64.getDecoder().decode(op.getString("inline_b64"))
                        else -> getBlob(scopeTag, fid)
                    }
                    items.add(PulledItem(fid, bytes))
                }
            }
            val headSeq = json.optLong("head_seq", since)
            scopeCursors[scopeTag] = maxOf(headSeq, since)
            if (!json.optBoolean("has_more", false)) break
        }
        return PullBatch(items, present)
    }

    fun getBlob(scopeTag: String, fileId: String): ByteArray {
        val path = "/v1/chains/$chainTag/scopes/$scopeTag/blobs/$fileId"
        val (status, body) = signedRequest("GET", path, "", ByteArray(0))
        if (status !in 200..299) throw IOException("Relay blob fetch failed ($status).")
        return body
    }

    fun removeFiles(scopeTag: String, ids: List<String>) {
        if (ids.isEmpty()) return
        val path = "/v1/chains/$chainTag/scopes/$scopeTag/ops"
        val body = JSONObject().put("file_ids", ids).toString().toByteArray()
        val (status, _) = signedRequest("DELETE", path, "", body)
        if (status !in 200..299 && status != 404) {
            throw SyncStorageUnavailable("Relay remove failed ($status).")
        }
    }

    fun startStream(onWake: () -> Unit) {
        closeStream()
        val path = "/v1/chains/$chainTag/stream"
        val sessionId = UUID.randomUUID().toString()
        val ts = clock()
        val sig = sign("GET", path, ts, ByteArray(0), deviceSeed)
        val wsUrl = relayUrl
            .replaceFirst("https://", "wss://")
            .replaceFirst("http://", "ws://") + "$path?session_id=$sessionId&replace=true"
        val req = Request.Builder()
            .url(wsUrl)
            .header("x-ardia-device", deviceId)
            .header("x-ardia-timestamp", ts.toString())
            .header("x-ardia-signature", sig)
            .build()
        activeSocket = client.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onMessage(webSocket: WebSocket, text: String) {
                    val frame = runCatching { JSONObject(text) }.getOrNull() ?: return
                    when (frame.optString("type")) {
                        "op" -> {
                            val scope = frame.optString("scope_tag", "")
                            val fid = frame.optString("file_id", "")
                            val inline = frame.optString("inline_b64", "")
                            if (scope.isNotEmpty() && fid.isNotEmpty() && inline.isNotEmpty() && inlineCache.size < 128) {
                                runCatching { Base64.getDecoder().decode(inline) }
                                    .onSuccess { inlineCache["$scope/$fid"] = it }
                            }
                            onWake()
                        }
                        "compacted", "key_rotated", "revoked" -> onWake()
                    }
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    if (activeSocket === webSocket) activeSocket = null
                }
            },
        )
    }

    fun closeStream() {
        activeSocket?.close(1000, "closed")
        activeSocket = null
    }

    private fun sign(
        method: String,
        path: String,
        timestampMs: Long,
        body: ByteArray,
        seed: ByteArray,
    ): String {
        val canonical = "$method\n$path\n$timestampMs\n${RelayEd25519.sha256Hex(body)}"
        return RelayEd25519.base64Url(RelayEd25519.sign(seed, canonical.toByteArray()))
    }

    private fun signedRequest(
        method: String,
        path: String,
        query: String,
        body: ByteArray,
        extraHeaders: Map<String, String> = emptyMap(),
        signingSeed: ByteArray = deviceSeed,
    ): Pair<Int, ByteArray> {
        if (cancelled.get()) throw SyncStorageUnavailable("Relay request cancelled.")
        val ts = clock()
        val sig = sign(method, path, ts, body, signingSeed)
        val url = if (query.isEmpty()) "$relayUrl$path" else "$relayUrl$path?$query"
        val reqBuilder = Request.Builder()
            .url(url)
            .header("x-ardia-device", deviceId)
            .header("x-ardia-timestamp", ts.toString())
            .header("x-ardia-signature", sig)
        for ((k, v) in extraHeaders) reqBuilder.header(k, v)
        val reqBody = if (method == "GET") null else body.toRequestBody("application/octet-stream".toMediaType())
        reqBuilder.method(method, reqBody)
        try {
            client.newCall(reqBuilder.build()).execute().use { resp ->
                return resp.code to (resp.body?.bytes() ?: ByteArray(0))
            }
        } catch (err: IOException) {
            throw SyncStorageUnavailable("Sync relay is unreachable.")
        }
    }

    companion object {
        const val DEFAULT_URL = "https://sync.ardia.dev"

        private val PLAIN_HTTP_HOSTS = setOf("127.0.0.1", "localhost", "10.0.2.2")

        fun isAllowedRelayUrl(url: String): Boolean {
            val parsed = url.trim().trimEnd('/').toHttpUrlOrNull() ?: return false
            if (parsed.username.isNotEmpty() || parsed.password.isNotEmpty()) return false
            if (parsed.query != null || parsed.fragment != null) return false
            return parsed.isHttps || parsed.host in PLAIN_HTTP_HOSTS
        }

        fun normalizeBaseUrl(url: String): String {
            require(isAllowedRelayUrl(url)) { "Relay URL must use https:// or loopback http://" }
            return url.trim().trimEnd('/')
        }
    }
}

internal class RelayChainMissing : SyncStorageUnavailable("Sync chain not found on relay.")
