package com.ardia.android.testing

import java.io.File
import java.net.InetAddress
import java.nio.file.Files
import java.security.KeyStore
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket
import kotlin.concurrent.thread

class HttpsSite(host: String, private val answer: (path: String) -> String) : AutoCloseable {
    private val folder: File = Files.createTempDirectory("https").toFile()
    private val server: SSLServerSocket
    val port: Int get() = server.localPort

    init {
        for (authority in listOf("person", "other")) keytool("-genkeypair", "-alias", authority, "-dname", "CN=$authority", "-ext", "bc:critical=ca:true", "-keyalg", "EC", "-keystore", authority)
        keytool("-genkeypair", "-alias", "site", "-dname", "CN=$host", "-keyalg", "EC", "-keystore", "site")
        keytool("-certreq", "-alias", "site", "-keystore", "site", "-file", "request")
        keytool("-gencert", "-alias", "person", "-keystore", "person", "-infile", "request", "-outfile", "signed", "-ext", "san=dns:$host")
        keytool("-exportcert", "-alias", "person", "-keystore", "person", "-file", "person.cer")
        keytool("-importcert", "-noprompt", "-alias", "person", "-keystore", "site", "-file", "person.cer")
        keytool("-importcert", "-noprompt", "-alias", "site", "-keystore", "site", "-file", "signed")
        val keys = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply { init(opened("site"), PASSWORD.toCharArray()) }
        val context = SSLContext.getInstance("TLS").apply { init(keys.keyManagers, null, null) }
        server = context.serverSocketFactory.createServerSocket(0, 50, InetAddress.getByName("localhost")) as SSLServerSocket
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    runCatching {
                        socket.use {
                            val reader = it.getInputStream().bufferedReader()
                            val path = reader.readLine().split(' ')[1]
                            while (reader.readLine().orEmpty().isNotEmpty()) Unit
                            val (head, body) = answer(path).split("\n\n", limit = 2).let { parts -> parts[0] to parts.getOrElse(1) { "" } }
                            it.getOutputStream().write("HTTP/1.1 $head\r\nConnection: close\r\n\r\n$body".toByteArray())
                        }
                    }
                }
            }
        }
    }

    fun authorities(vararg entries: Pair<String, String>): KeyStore = KeyStore.getInstance("PKCS12").apply {
        load(null)
        for ((alias, authority) in entries) setCertificateEntry(alias, opened(authority).getCertificate(authority))
    }

    private fun keytool(vararg arguments: String) {
        val ran = ProcessBuilder(listOf("${System.getProperty("java.home")}/bin/keytool") + arguments + listOf("-storepass", PASSWORD, "-storetype", "PKCS12")).directory(folder).redirectErrorStream(true).start()
        val said = ran.inputStream.bufferedReader().readText()
        check(ran.waitFor() == 0) { said }
    }

    private fun opened(file: String): KeyStore = KeyStore.getInstance("PKCS12").apply { folder.resolve(file).inputStream().use { load(it, PASSWORD.toCharArray()) } }

    override fun close() {
        server.close()
        folder.deleteRecursively()
    }

    private companion object {
        const val PASSWORD = "password"
    }
}
