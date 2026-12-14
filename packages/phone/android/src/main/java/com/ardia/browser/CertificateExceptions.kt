package com.ardia.browser

import java.net.URI
import java.security.MessageDigest
import java.util.UUID

data class UntrustedSite(val host: String, val port: Int, val fingerprint: String) {
    companion object {
        private const val HTTPS_PORT = 443

        fun of(url: String?, fingerprint: String?): UntrustedSite? {
            val address = url?.let { runCatching { URI(it.trim()) }.getOrNull() } ?: return null
            if (!address.scheme.equals("https", ignoreCase = true)) return null
            return of(address.host ?: return null, address.port, fingerprint)
        }

        fun of(rawHost: String, port: Int, fingerprint: String?): UntrustedSite? {
            val host = normalizedHost(rawHost) ?: return null
            val print = fingerprint?.takeIf { it.isNotEmpty() } ?: return null
            return UntrustedSite(host, normalizedPort(port), print)
        }

        fun fingerprint(certificate: ByteArray?): String? {
            if (certificate == null || certificate.isEmpty()) return null
            return MessageDigest.getInstance("SHA-256").digest(certificate).joinToString("") { "%02x".format(it) }
        }

        internal fun normalizedHost(raw: String): String? {
            val host = raw.trim().lowercase().removeSurrounding("[", "]")
            return host.ifEmpty { null }
        }

        internal fun normalizedPort(port: Int): Int = if (port > 0) port else HTTPS_PORT
    }
}

class CertificateRefusal(val token: String, val site: UntrustedSite, val address: String) {
    companion object {
        fun of(url: String?, fingerprint: String?, token: String = UUID.randomUUID().toString()): CertificateRefusal? {
            val address = url?.trim() ?: return null
            if (token.isEmpty()) return null
            val site = UntrustedSite.of(address, fingerprint) ?: return null
            return CertificateRefusal(token, site, address)
        }
    }
}

class CertificateExceptions {
    private data class Key(val site: UntrustedSite, val isPrivate: Boolean)

    private val allowed = HashSet<Key>()

    @Synchronized
    fun allow(site: UntrustedSite, isPrivate: Boolean) {
        allowed += Key(site, isPrivate)
    }

    fun approve(refusal: CertificateRefusal?, token: String, shownToken: String?, isPrivate: Boolean): String? {
        if (refusal == null || token.isEmpty() || refusal.token != token || shownToken != token) return null
        allow(refusal.site, isPrivate)
        return refusal.address
    }

    @Synchronized
    fun allows(host: String, port: Int, fingerprint: String?, isPrivate: Boolean): Boolean {
        val site = UntrustedSite.of(host, port, fingerprint) ?: return false
        return Key(site, isPrivate) in allowed
    }

    fun allows(url: String?, fingerprint: String?, isPrivate: Boolean): Boolean {
        val site = UntrustedSite.of(url, fingerprint) ?: return false
        return allows(site.host, site.port, site.fingerprint, isPrivate)
    }

    fun letsThrough(url: String?, fingerprint: String?, isPrivate: Boolean, proceed: () -> Unit, forgetWebViewDecisions: () -> Unit): Boolean {
        if (!allows(url, fingerprint, isPrivate)) return false
        proceed()
        forgetWebViewDecisions()
        return true
    }

    @Synchronized
    fun covers(url: String?, isPrivate: Boolean): Boolean {
        val address = url?.let { runCatching { URI(it.trim()) }.getOrNull() } ?: return false
        if (!address.scheme.equals("https", ignoreCase = true)) return false
        val host = address.host?.let(UntrustedSite::normalizedHost) ?: return false
        return allowed.any { it.isPrivate == isPrivate && it.site.host == host }
    }

    fun securityOf(url: String?, sawInsecureContent: Boolean, isPrivate: Boolean): PageSecurity =
        if (covers(url, isPrivate)) PageSecurity.Insecure else PageSecurity.of(url, sawInsecureContent)

    @Synchronized
    fun forgetPrivate() {
        allowed.removeAll { it.isPrivate }
    }
}
