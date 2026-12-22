package com.ardia.android.ui

import com.ardia.browser.BrowserUrl
import com.ardia.mobile.cleanTitle

object HomeScreenLabel {
    const val LONGEST = 80
    private val unpairedSurrogate = Regex("\\p{Cs}")

    fun of(title: String, url: String): String {
        val clean = cleanTitle(title.replace(unpairedSurrogate, "\uFFFD"))
        val shown = if (clean.codePoints().anyMatch(::isVisible)) clean else BrowserUrl.rawHost(url) ?: url
        if (shown.codePointCount(0, shown.length) <= LONGEST) return shown
        return shown.substring(0, shown.offsetByCodePoints(0, LONGEST - 1)).trimEnd() + "…"
    }

    private fun isVisible(point: Int): Boolean = !Character.isSpaceChar(point) && Character.getType(point) != Character.FORMAT.toInt()
}
