package com.ardia.android.system

import com.ardia.android.testing.HttpsSite
import com.ardia.browser.SystemTrust
import java.io.File
import java.io.IOException
import java.net.URL
import java.security.KeyStore
import java.security.KeyStoreException
import javax.net.ssl.SSLHandshakeException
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

    private fun authorities(vararg entries: Pair<String, String>): KeyStore = site.authorities(*entries)

    private fun fetches(trust: SystemTrust): List<() -> Int> {
        val address = URL("https://localhost:${site.port}/")
        val client = trust.client().build()
        return listOf({ client.newCall(Request.Builder().url(address).build()).execute().use { it.code } }, { trust.open(address).responseCode })
    }

    companion object {
        private lateinit var site: HttpsSite

        @JvmStatic
        @BeforeClass
        fun start() {
            site = HttpsSite("localhost") { "200 OK\r\nContent-Length: 0" }
        }

        @JvmStatic
        @AfterClass
        fun stop() = site.close()
    }
}
