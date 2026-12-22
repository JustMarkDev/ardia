package com.ardia.sync

import java.net.InetAddress
import java.util.concurrent.TimeUnit
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse

internal fun driveServer(run: (FakeDrive) -> Unit) {
    val fake = FakeDrive()
    try {
        run(fake)
        assertFalse("The test expected calls that did not arrive", fake.hasAnswers())
    } finally {
        fake.close()
    }
}

internal class FakeDrive {
    private val server = MockWebServer().apply { start(InetAddress.getByName("127.0.0.1"), 0) }
    private var queued = 0
    private val captured = mutableListOf<RecordedRequest>()
    val paths: List<String> get() = requests().map { it.requestUrl!!.encodedPath }
    val uploads: List<ByteArray> get() = requests().map { it.body.clone().readByteArray() }
    val methods: List<String?> get() = requests().map { it.method }

    fun client(
        clock: () -> Long = System::currentTimeMillis,
        nanoTime: () -> Long = System::nanoTime,
        token: () -> String = { "test-token" },
        refused: (Int) -> Unit = {},
        cachedToken: () -> String? = { "test-token" },
    ) = GoogleDriveClient(
        token, { status, _ -> refused(status) }, server.url("/"), clock,
        jitter = { 1000L }, nanoTime = nanoTime, cachedToken = cachedToken,
    )

    fun answer(status: Int, body: String, retryAfter: String? = null) = answer(status, body.toByteArray(), retryAfter)

    fun answer(status: Int, bytes: ByteArray, retryAfter: String? = null) {
        val response = MockResponse().setResponseCode(status).setBody(Buffer().write(bytes))
        retryAfter?.let { response.setHeader("Retry-After", it) }
        server.enqueue(response)
        queued++
    }

    fun hasAnswers() = queued != server.requestCount

    private fun requests(): List<RecordedRequest> {
        while (captured.size < server.requestCount) {
            val request = checkNotNull(server.takeRequest(1, TimeUnit.SECONDS))
            assertEquals("Bearer test-token", request.getHeader("Authorization"))
            captured += request
        }
        return captured
    }

    fun close() = server.shutdown()
}
