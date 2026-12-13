package com.ardia.android.chatgpt

import com.ardia.chatgpt.LoopbackRequest
import java.io.ByteArrayOutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import kotlinx.coroutines.CompletableDeferred

class ChatGPTLoopback private constructor(private val socket: ServerSocket, private val returnUrl: String) {
    val port: Int = socket.localPort
    val outcome = CompletableDeferred<LoopbackRequest.Outcome>()

    @Volatile private var expectedState = ""
    @Volatile private var savedClientId: String? = null
    private val clients = Executors.newFixedThreadPool(MAXIMUM_CLIENTS)
    private val slots = Semaphore(MAXIMUM_CLIENTS)
    private val acceptor = Thread({ acceptClients() }, "ardia-chatgpt-loopback").apply { isDaemon = true }

    fun expect(state: String, savedClientId: String?) {
        expectedState = state
        this.savedClientId = savedClientId
        if (!acceptor.isAlive) acceptor.start()
    }

    fun stop() {
        runCatching { socket.close() }
        clients.shutdownNow()
    }

    private fun acceptClients() {
        while (!socket.isClosed) {
            val client = runCatching { socket.accept() }.getOrNull() ?: return
            if (!slots.tryAcquire()) {
                runCatching { client.close() }
                continue
            }
            runCatching {
                clients.execute {
                    try {
                        serve(client)
                    } finally {
                        slots.release()
                    }
                }
            }.onFailure {
                slots.release()
                runCatching { client.close() }
            }
        }
    }

    private fun serve(client: Socket) = client.use {
        runCatching {
            client.soTimeout = CLIENT_DEADLINE_MS
            val head = readHead(client) ?: return@runCatching
            var reply = LoopbackRequest.evaluate(head, port, expectedState, savedClientId)
            if (reply is LoopbackRequest.Reply.Finish && !outcome.complete(reply.outcome)) reply = LoopbackRequest.Reply.NotFound
            client.getOutputStream().apply {
                write(response(reply, returnUrl))
                flush()
            }
            client.shutdownOutput()
        }
    }

    private fun readHead(client: Socket): String? {
        val input = client.getInputStream()
        val buffer = ByteArrayOutputStream()
        val chunk = ByteArray(4096)
        val started = System.currentTimeMillis()
        while (buffer.size() < MAXIMUM_REQUEST_BYTES) {
            if (System.currentTimeMillis() - started > CLIENT_DEADLINE_MS) return null
            val count = input.read(chunk)
            if (count <= 0) return null
            buffer.write(chunk, 0, count)
            val text = buffer.toString(Charsets.UTF_8.name())
            val end = text.indexOf("\r\n\r\n")
            if (end >= 0) return text.substring(0, end)
        }
        return null
    }

    companion object {
        const val RETURN_SCHEME = "ardiarust-chatgpt"
        const val RETURN_URL = "$RETURN_SCHEME://signed-in"
        private const val MAXIMUM_REQUEST_BYTES = 16 * 1024
        private const val MAXIMUM_CLIENTS = 8
        private const val CLIENT_DEADLINE_MS = 10_000

        fun start(returnUrl: String = RETURN_URL): ChatGPTLoopback {
            val socket = ServerSocket()
            socket.reuseAddress = false
            socket.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0), MAXIMUM_CLIENTS)
            return ChatGPTLoopback(socket, returnUrl)
        }

        fun response(reply: LoopbackRequest.Reply, returnUrl: String): ByteArray {
            if (reply !is LoopbackRequest.Reply.Finish) return LoopbackRequest.response(reply)
            val headers = "Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n"
            val body = "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>Return to Ardia</title><body style=\"font:17px system-ui;margin:20vh 24px\"><h1>Return to Ardia</h1><p>You can close this tab.</p><p><a href=\"$returnUrl\">Back to Ardia</a></p>"
            val size = body.toByteArray().size
            return "HTTP/1.1 302 Found\r\n${headers}Location: $returnUrl\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: $size\r\n\r\n$body".toByteArray()
        }
    }
}
