package com.ardia.android.system

import com.ardia.browser.SystemTrust
import java.io.File
import java.io.IOException
import java.net.InetAddress
import java.net.URL
import java.nio.file.Files
import java.security.KeyStore
import java.security.KeyStoreException
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLServerSocket
import kotlin.concurrent.thread
import okhttp3.Request
import org.junit.AfterClass
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Test

class SystemTrustTest {
    @Test
    fun aCertificateFromAPersonsAuthorityIsRefused() {
        val store = authorities("system:0" to "other", "user:0" to "person")
        assertEquals(listOf("system:0"), SystemTrust.systemOnly { store }.aliases().toList())
        for (fetch in fetches(SystemTrust { SystemTrust.systemOnly { store } })) assertThrows(SSLHandshakeException::class.java) { fetch() }
    }

    @Test
    fun theSameCertificateLoadsWhenItsAuthorityIsTrusted() {
        val pages = authorities("system:0" to "other", "user:0" to "person")
        val system = SystemTrust.systemOnly { authorities("system:0" to "person", "user:0" to "other") }
        for (trusted in listOf(pages, system)) for (fetch in fetches(SystemTrust { trusted })) assertEquals(200, fetch())
    }

    @Test
    fun aStoreWithNothingUsableRefusesEverySiteWithoutFailingToBuild() {
        val stores = listOf<() -> KeyStore>({ authorities("user:0" to "person") }, { throw KeyStoreException("no store") })
        for (store in stores) for (fetch in fetches(SystemTrust { SystemTrust.systemOnly(store) })) assertThrows(IOException::class.java) { fetch() }
    }

    @Test
    fun turningAnAuthorityOffAppliesToClientsAlreadyBuilt() {
        var store = authorities("system:0" to "other", "system:1" to "person")
        val trust = SystemTrust { SystemTrust.systemOnly { store } }
        val fetches = fetches(trust)
        repeat(2) { for (fetch in fetches) assertEquals(200, fetch()) }
        store = authorities("system:0" to "other")
        trust.changed()
        for (fetch in fetches) assertThrows(SSLHandshakeException::class.java) { fetch() }
        store = authorities("system:0" to "other", "system:1" to "person")
        trust.changed()
        for (fetch in fetches) assertEquals(200, fetch())
    }

    @Test
    fun androidsTrustStoreChangesReachEveryClient() {
        val launch = File("src/main/kotlin/com/ardia/android/ArdiaRustApp.kt").readText().substringAfter("override fun onCreate() {").substringBefore("\n    }\n")
        assertTrue("SystemTrust.watch(this)" in launch)
        val trust = File("../../../packages/phone/android/src/main/java/com/ardia/browser/SystemTrust.kt").readText()
        assertTrue("IntentFilter(KeyChain.ACTION_TRUST_STORE_CHANGED)" in trust)
        assertTrue("override fun onReceive(context: Context, intent: Intent) = system.changed()" in trust)
    }

    @Test
    fun noMediaSessionLeavesArtworkToMedia3sOwnClient() {
        val sessions = File("../../../packages/phone/android/src/main/java").walkTopDown().filter { it.extension == "kt" }
            .flatMap { it.readLines() }.filter { "MediaSession.Builder(" in it }.toList()
        assertTrue(sessions.isNotEmpty())
        for (session in sessions) assertTrue("needs #13304: $session", ".setBitmapLoader(" in session)
    }

    @Test
    fun everyNativeClientIsBuiltBySystemTrust() {
        val builds = Regex("""\bOkHttpClient(?:\.Builder)?\(|\.openConnection\(|\.openStream\(|\bSSLContext\b|\bTrustManagerFactory\b|\bX509TrustManager\b|\bsslSocketFactory\b|\bSSLSocketFactory\b|\bHttpsURLConnection\b|\bSSLCertificateSocketFactory\b""")
        val phone = File("../../../packages/phone/android/src/main/java")
        val sources = listOf(File("src/main/kotlin"), phone).flatMap { root -> root.walkTopDown().filter { it.extension == "kt" || it.extension == "java" } }
        assertTrue(sources.size > 200)
        assertEquals(listOf(phone.resolve("com/ardia/browser/SystemTrust.kt")), sources.filter { builds.containsMatchIn(it.readText()) })
    }

    companion object {
        private const val PASSWORD = "password"
        private val folder = Files.createTempDirectory("trust").toFile()
        private lateinit var server: SSLServerSocket

        private fun keytool(vararg arguments: String) {
            val ran = ProcessBuilder(listOf("${System.getProperty("java.home")}/bin/keytool") + arguments + listOf("-storepass", PASSWORD, "-storetype", "PKCS12")).directory(folder).redirectErrorStream(true).start()
            val said = ran.inputStream.bufferedReader().readText()
            check(ran.waitFor() == 0) { said }
        }

        private fun opened(file: String): KeyStore = KeyStore.getInstance("PKCS12").apply { folder.resolve(file).inputStream().use { load(it, PASSWORD.toCharArray()) } }

        private fun authorities(vararg entries: Pair<String, String>): KeyStore = KeyStore.getInstance("PKCS12").apply {
            load(null)
            for ((alias, authority) in entries) setCertificateEntry(alias, opened(authority).getCertificate(authority))
        }

        private fun fetches(trust: SystemTrust): List<() -> Int> {
            val address = URL("https://localhost:${server.localPort}/")
            val client = trust.client().build()
            return listOf({ client.newCall(Request.Builder().url(address).build()).execute().use { it.code } }, { trust.open(address).responseCode })
        }

        @JvmStatic
        @BeforeClass
        fun start() {
            for (authority in listOf("person", "other")) keytool("-genkeypair", "-alias", authority, "-dname", "CN=$authority", "-ext", "bc:critical=ca:true", "-keyalg", "EC", "-keystore", authority)
            keytool("-genkeypair", "-alias", "site", "-dname", "CN=localhost", "-keyalg", "EC", "-keystore", "site")
            keytool("-certreq", "-alias", "site", "-keystore", "site", "-file", "request")
            keytool("-gencert", "-alias", "person", "-keystore", "person", "-infile", "request", "-outfile", "signed", "-ext", "san=dns:localhost")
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
                                while (reader.readLine().orEmpty().isNotEmpty()) Unit
                                it.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                            }
                        }
                    }
                }
            }
        }

        @JvmStatic
        @AfterClass
        fun stop() {
            server.close()
            folder.deleteRecursively()
        }
    }
}
