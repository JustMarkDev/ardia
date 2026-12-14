package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CertificateExceptionsTest {
    private val leaf = UntrustedSite.fingerprint(byteArrayOf(1, 2, 3))
    private val other = UntrustedSite.fingerprint(byteArrayOf(4, 5, 6))

    @Test
    fun aSiteIsLetThroughOnlyWithTheCertificateItWasRefusedWith() {
        val exceptions = CertificateExceptions()
        exceptions.allow(UntrustedSite.of("https://Self-Signed.example:8443/a", leaf)!!, isPrivate = false)

        assertTrue(exceptions.allows("self-signed.example", 8443, leaf, isPrivate = false))
        assertTrue(exceptions.allows("https://self-signed.example:8443/other#x", leaf, isPrivate = false))
        assertFalse(exceptions.allows("self-signed.example", 8443, other, isPrivate = false))
        assertFalse(exceptions.allows("self-signed.example", 8443, null, isPrivate = false))
        assertFalse(exceptions.allows("self-signed.example", 443, leaf, isPrivate = false))
        assertFalse(exceptions.allows("other.example", 8443, leaf, isPrivate = false))
    }

    @Test
    fun privateAndNormalPagesKeepSeparateExceptionsAndPrivateOnesEndWithTheSession() {
        val exceptions = CertificateExceptions()
        val site = UntrustedSite.of("https://expired.example/", leaf)!!
        exceptions.allow(site, isPrivate = true)

        assertFalse(exceptions.allows("expired.example", 443, leaf, isPrivate = false))
        assertTrue(exceptions.allows("expired.example", -1, leaf, isPrivate = true))
        assertTrue(exceptions.covers("https://expired.example/page", isPrivate = true))
        assertFalse(exceptions.covers("https://expired.example/page", isPrivate = false))

        exceptions.allow(site, isPrivate = false)
        exceptions.forgetPrivate()
        assertFalse(exceptions.allows("expired.example", 443, leaf, isPrivate = true))
        assertTrue(exceptions.allows("expired.example", 443, leaf, isPrivate = false))
    }

    @Test
    fun onlyHttpsAddressesWithACertificateCanBeRefusedAndVisited() {
        assertNull(UntrustedSite.of("http://plain.example/", leaf))
        assertNull(UntrustedSite.of("https://plain.example/", null))
        assertNull(UntrustedSite.of("https://plain.example/", ""))
        assertNull(UntrustedSite.of("not a url", leaf))
        assertNull(UntrustedSite.fingerprint(ByteArray(0)))
        assertEquals("::1", UntrustedSite.of("https://[::1]:9000/", leaf)?.host)
        assertNull(CertificateRefusal.of("https://expired.example/", leaf, token = ""))
        assertNotNull(CertificateRefusal.of("https://expired.example/", leaf))
    }

    @Test
    fun aVisitIsApprovedOnlyForTheRefusalStillShown() {
        val exceptions = CertificateExceptions()
        val refusal = CertificateRefusal.of("https://expired.example/path", leaf, token = "tok-1")!!

        assertNull(exceptions.approve(refusal, "tok-2", "tok-1", isPrivate = false))
        assertNull(exceptions.approve(refusal, "tok-1", null, isPrivate = false))
        assertNull(exceptions.approve(refusal, "", "", isPrivate = false))
        assertNull(exceptions.approve(null, "tok-1", "tok-1", isPrivate = false))
        assertFalse(exceptions.allows("expired.example", 443, leaf, isPrivate = false))

        assertEquals("https://expired.example/path", exceptions.approve(refusal, "tok-1", "tok-1", isPrivate = false))
        assertTrue(exceptions.allows("expired.example", 443, leaf, isPrivate = false))
    }

    @Test
    fun onlyACertificateFailureCarriesAVisitToken() {
        assertEquals("tok", PageLoadFailure.Network(NetworkFailure.NotPrivate, "tok").certificateVisitToken)
        assertNull(PageLoadFailure.Network(NetworkFailure.NotPrivate).certificateVisitToken)
        assertNull(PageLoadFailure.Network(NetworkFailure.NotPrivate, "").certificateVisitToken)
        assertNull(PageLoadFailure.Network(NetworkFailure.Offline, "tok").certificateVisitToken)
        assertNull(PageLoadFailure.Crashed.certificateVisitToken)
    }

    @Test
    fun webViewForgetsEachProceedRightAwaySoAnApprovedPortNeverAdmitsAnotherPortOnTheSameHost() {
        val exceptions = CertificateExceptions()
        exceptions.allow(UntrustedSite.of("https://cert.example:8443/", leaf)!!, isPrivate = false)
        val calls = mutableListOf<String>()
        val letsThrough = { url: String, print: String? ->
            exceptions.letsThrough(url, print, isPrivate = false, { calls += "proceed" }, { calls += "forget" })
        }

        assertTrue(letsThrough("https://cert.example:8443/a", leaf))
        assertEquals(listOf("proceed", "forget"), calls)
        assertTrue(letsThrough("https://cert.example:8443/b", leaf))
        assertEquals(listOf("proceed", "forget", "proceed", "forget"), calls)

        calls.clear()
        assertFalse(letsThrough("https://cert.example/", leaf))
        assertFalse(letsThrough("https://cert.example:443/", leaf))
        assertFalse(letsThrough("https://cert.example:8443/", other))
        assertTrue(calls.isEmpty())
    }

    @Test
    fun aHostWithAnExceptionIsNeverReportedSecureOnAnyPortOfThatSession() {
        val exceptions = CertificateExceptions()
        exceptions.allow(UntrustedSite.of("https://cert.example:8443/", leaf)!!, isPrivate = false)

        assertEquals(PageSecurity.Insecure, exceptions.securityOf("https://cert.example:8443/", sawInsecureContent = false, isPrivate = false))
        assertEquals(PageSecurity.Insecure, exceptions.securityOf("https://cert.example/", sawInsecureContent = false, isPrivate = false))
        assertEquals(PageSecurity.Insecure, exceptions.securityOf("https://CERT.example:9443/x", sawInsecureContent = false, isPrivate = false))
        assertEquals(PageSecurity.Secure, exceptions.securityOf("https://cert.example/", sawInsecureContent = false, isPrivate = true))
        assertEquals(PageSecurity.Secure, exceptions.securityOf("https://other.example/", sawInsecureContent = false, isPrivate = false))
        assertEquals(PageSecurity.Mixed, exceptions.securityOf("https://other.example/", sawInsecureContent = true, isPrivate = false))
        assertEquals(PageSecurity.of(null, false), exceptions.securityOf(null, sawInsecureContent = false, isPrivate = false))
    }
}
