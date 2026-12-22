package com.ardia.research

import com.ardia.design.HttpFaviconFetcher
import kotlinx.coroutines.runBlocking
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ResearchAddressPolicyTest {
    private val table = org.json.JSONObject(java.io.File(System.getProperty("ardia.phonePackage"), "research-addresses.json").readText())

    private fun urls(key: String): List<String> = table.getJSONArray(key).let { list -> (0 until list.length()).map { list.getString(it) } }

    @Test
    fun refusesEveryAddressInTheSharedTable() {
        assertTrue(urls("refused").size > 40)
        for (url in urls("refused")) assertFalse(url, ResearchAddressPolicy.allowsUrl(url))
    }

    @Test
    fun allowsEveryPublicAddressInTheSharedTable() {
        for (url in urls("allowed")) assertTrue(url, ResearchAddressPolicy.allowsUrl(url))
    }

    @Test
    fun onlyGetIsFetched() {
        FakeWeb().use { web ->
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val post = Request.Builder().url("http://public.example/form").post("x".toRequestBody()).build()
            assertTrue(runCatching { runBlocking { fetch.exchange(post, 5_000) { it.code } } }.exceptionOrNull() is java.net.ProtocolException)
            assertTrue(web.requested.isEmpty())
        }
    }

    @Test
    fun literalFormsDecodeToTheSameAddress() {
        val loopback = listOf(127, 0, 0, 1).map { it.toByte() }
        for (form in listOf("127.0.0.1", "127.1", "0x7f000001", "2130706433", "017700000001", "0177.0.0.1", "0x7f.0.0.1")) {
            assertEquals(form, loopback, ResearchAddressPolicy.literalAddress(form)?.toList())
        }
        assertNull(ResearchAddressPolicy.literalAddress("256.0.0.1"))
        assertNull(ResearchAddressPolicy.literalAddress("example.com"))
    }

    @Test
    fun dnsRefusesNamesThatResolveToPrivateAddresses() {
        FakeWeb().use { web ->
            val dns = ResearchDns(web.names)
            assertEquals(1, dns.lookup("public.example").size)
            for (host in listOf("rebind.example", "mixed.example", "mapped.example", "localhost", "10.0.0.1")) {
                assertTrue(host, runCatching { dns.lookup(host) }.exceptionOrNull() is ResearchAddressRefused)
            }
        }
    }

    @Test
    fun redirectHopsToPrivateAddressesReturnNoText() {
        FakeWeb().use { web ->
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val targets = listOf(
                "http://127.0.0.1/secret",
                "http://[::1]/secret",
                "http://169.254.169.254/latest/meta-data/",
                "http://10.1.2.3/secret",
                "http://192.168.0.1/secret",
                "http://0x7f000001/secret",
                "http://2130706433/secret",
                "http://[::ffff:127.0.0.1]/secret",
                "http://rebind.example/secret",
                "http://public.example:8080/secret",
            )
            for (served in listOf("127.0.0.1/secret", "[::1]/secret", "169.254.169.254/latest/meta-data/", "10.1.2.3/secret", "192.168.0.1/secret", "rebind.example/secret", "public.example:8080/secret")) web.page(served, "private service text")
            for ((index, target) in targets.withIndex()) {
                web.redirect("public.example/hop$index", target)
                val text = runCatching {
                    runBlocking { fetch.exchange(Request.Builder().url("http://public.example/hop$index").build(), 5_000) { it.body?.string() } }
                }
                assertTrue(target, text.exceptionOrNull() is ResearchAddressRefused)
                assertFalse(target, text.getOrNull().orEmpty().contains("private"))
            }
            assertTrue(web.requested.none { !it.startsWith("public.example/") })
        }
    }

    @Test
    fun faviconsAreFetchedOnlyFromThePublicWeb() {
        FakeWeb().use { web ->
            val fetcher = HttpFaviconFetcher(names = web.names, sockets = web.sockets)
            web.page("public.example/favicon.ico", "public icon")
            web.redirect("public.example/moved.ico", "http://192.168.0.1/favicon.ico")
            web.redirect("public.example/rebound.ico", "http://rebind.example/favicon.ico")
            web.page("rebind.example/favicon.ico", "private icon")
            web.page("192.168.0.1/favicon.ico", "router icon")
            runBlocking {
                assertNotNull(fetcher.fetch("http://public.example/favicon.ico"))
                assertNull(fetcher.fetch("http://public.example/moved.ico"))
                assertNull(fetcher.fetch("http://public.example/rebound.ico"))
                assertNull(fetcher.fetch("http://rebind.example/favicon.ico"))
                assertNull(fetcher.fetch("http://192.168.0.1/favicon.ico"))
                assertNull(fetcher.fetch("http://010.0.0.1/favicon.ico"))
                assertNull(fetcher.fetch("http://93.184.216.34./favicon.ico"))
                assertNull(fetcher.fetch("https://[1:2:3:4:5:6:7::8]/favicon.ico"))
            }
            assertFalse(ResearchAddressPolicy.allowsHost("010.0.0.1"))
            assertFalse(ResearchAddressPolicy.allowsHost("93.184.216.34."))
            assertFalse(ResearchAddressPolicy.allowsUrl("https://[1:2:3:4:5:6:7::8]/"))
            assertTrue(web.requested.none { it.startsWith("rebind.example") || it.startsWith("192.168.0.1") || it.startsWith("010.0.0.1") || it.startsWith("93.184.216.34.") })
        }
    }

    @Test
    fun aRedirectChainBetweenPublicPagesStillLoads() {
        FakeWeb().use { web ->
            web.redirect("public.example/start", "http://www.public.example/next")
            web.redirect("www.public.example/next", "/article")
            web.page("www.public.example/article", "public research text")
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val text = runBlocking { fetch.exchange(Request.Builder().url("http://public.example/start").build(), 5_000) { it.body?.string() } }
            assertTrue(text.orEmpty().contains("public research text"))
        }
    }

    @Test
    fun theFirstUrlIsCheckedBeforeAnyConnection() {
        FakeWeb().use { web ->
            web.page("127.0.0.1/secret", "private router text")
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val result = runCatching { runBlocking { fetch.exchange(Request.Builder().url("http://127.0.0.1/secret").build(), 5_000) { it.body?.string() } } }
            assertTrue(result.exceptionOrNull() is ResearchAddressRefused)
            assertTrue(web.requested.isEmpty())
        }
    }

    @Test
    fun crossOriginRedirectDropsCredentialHeaders() {
        FakeWeb().use { web ->
            web.redirect("public.example/auth", "http://www.public.example/target")
            web.page("www.public.example/target", "done")
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val request = Request.Builder()
                .url("http://public.example/auth")
                .header("Authorization", "Bearer secret")
                .header("Cookie", "sid=123")
                .header("Proxy-Authorization", "Basic abc")
                .build()
            val text = runBlocking { fetch.exchange(request, 5_000) { it.body?.string() } }
            assertTrue(text.orEmpty().contains("done"))
            val targetHeaders = web.seenHeaders["www.public.example/target"].orEmpty()
            assertFalse(targetHeaders.containsKey("authorization"))
            assertFalse(targetHeaders.containsKey("cookie"))
            assertFalse(targetHeaders.containsKey("proxy-authorization"))
        }
    }
}
