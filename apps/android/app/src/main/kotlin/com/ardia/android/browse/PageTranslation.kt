package com.ardia.android.browse

import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.util.Locale

object PageTranslation {
    const val PROXY_HOST_SUFFIX = ".translate.goog"
    const val START_HOST = "translate.google.com"
    private const val SHORTEST_CODE = 2
    private const val LONGEST_CODE = 12

    fun url(page: String, language: String): String? {
        val parsed = runCatching { URI(page) }.getOrNull() ?: return null
        val scheme = parsed.scheme?.lowercase() ?: return null
        if (scheme != "https" && scheme != "http") return null
        if (parsed.host.isNullOrEmpty() || !isLanguageCode(language)) return null
        return "https://$START_HOST/translate?sl=auto&tl=${encode(language)}&u=${encode(page)}"
    }

    fun chosenLanguage(url: String): String? {
        val parsed = runCatching { URI(url) }.getOrNull() ?: return null
        val host = parsed.host?.lowercase() ?: return null
        val name = when {
            host.endsWith(PROXY_HOST_SUFFIX) -> "_x_tr_tl"
            host == START_HOST && parsed.path == "/translate" -> "tl"
            else -> return null
        }
        val value = queryItems(parsed.rawQuery).lastOrNull { it.first == name }?.second ?: return null
        return value.takeIf(::isLanguageCode)
    }

    fun isTranslated(url: String): Boolean {
        val host = runCatching { URI(url).host }.getOrNull()?.lowercase() ?: return false
        return host.endsWith(PROXY_HOST_SUFFIX) || host == START_HOST
    }

    fun systemLanguage(preferred: List<Locale> = listOf(Locale.getDefault())): String {
        val first = preferred.firstOrNull() ?: return "en"
        val code = first.language.ifEmpty { first.toLanguageTag().take(SHORTEST_CODE) }
        if (code == "zh") {
            val traditional = first.script == "Hant" || first.country == "TW" || first.country == "HK"
            return if (traditional) "zh-TW" else "zh-CN"
        }
        return if (isLanguageCode(code)) code else "en"
    }

    fun displayName(language: String, locale: Locale = Locale.getDefault()): String? {
        if (!isLanguageCode(language)) return null
        val name = Locale.forLanguageTag(language).getDisplayName(locale)
        return name.takeIf { it.isNotBlank() && it != language }
    }

    fun asks(isPrivate: Boolean, confirmed: Boolean): Boolean = isPrivate || !confirmed

    fun isLanguageCode(value: String): Boolean {
        if (value.length !in SHORTEST_CODE..LONGEST_CODE || value == "auto") return false
        return value.all { it.code < 128 && (it.isLetter() || it == '-') }
    }

    private fun encode(value: String): String = URLEncoder.encode(value, Charsets.UTF_8.name())

    private fun queryItems(raw: String?): List<Pair<String, String>> {
        if (raw.isNullOrEmpty()) return emptyList()
        return raw.split('&').mapNotNull { part ->
            if (part.isEmpty()) return@mapNotNull null
            val name = part.substringBefore('=')
            val value = if ('=' in part) part.substringAfter('=') else ""
            runCatching { URLDecoder.decode(name, Charsets.UTF_8.name()) to URLDecoder.decode(value, Charsets.UTF_8.name()) }.getOrNull()
        }
    }
}
