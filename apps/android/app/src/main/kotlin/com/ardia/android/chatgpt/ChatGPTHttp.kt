package com.ardia.android.chatgpt

import com.ardia.browser.SystemTrust
import com.ardia.chatgpt.ChatGPTFailure
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.CookieJar
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

object ChatGPTHttp {
    private const val MAXIMUM_BODY_BYTES = 1024L * 1024

    private val base: OkHttpClient by lazy {
        SystemTrust.client()
            .followRedirects(false)
            .followSslRedirects(false)
            .cookieJar(CookieJar.NO_COOKIES)
            .cache(null)
            .build()
    }

    private fun client(timeoutSeconds: Long): OkHttpClient =
        base.newBuilder().callTimeout(timeoutSeconds, TimeUnit.SECONDS).readTimeout(timeoutSeconds, TimeUnit.SECONDS).build()

    suspend fun send(request: Request, timeoutSeconds: Long): Pair<String, Int> = exchange(request, timeoutSeconds) { response ->
        (bounded(response, MAXIMUM_BODY_BYTES) ?: throw ChatGPTFailure.Network) to response.code
    }

    suspend fun <T> exchange(request: Request, timeoutSeconds: Long, read: suspend (Response) -> T): T = coroutineScope {
        val call = client(timeoutSeconds).newCall(request)
        val guard = launch(Dispatchers.Unconfined, start = CoroutineStart.UNDISPATCHED) {
            try {
                awaitCancellation()
            } finally {
                call.cancel()
            }
        }
        try {
            withContext(Dispatchers.IO) {
                val response = try {
                    call.execute()
                } catch (error: IOException) {
                    ensureActive()
                    throw ChatGPTFailure.Network
                }
                response.use { read(it) }
            }
        } finally {
            guard.cancel()
        }
    }

    fun bounded(response: Response, limit: Long): String? = runCatching {
        val source = response.body?.source() ?: return@runCatching ""
        source.request(limit)
        source.buffer.readUtf8(minOf(source.buffer.size, limit))
    }.getOrNull()
}
