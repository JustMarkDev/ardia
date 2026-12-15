package com.ardia.android.browse

import com.ardia.browser.Page
import com.ardia.browser.PressTarget

class Peek(val id: String, val sourceTabId: String, val isPrivate: Boolean, val url: String, val page: Page)

data class PeekPromotion(val url: String, val title: String?, val isPrivate: Boolean, val after: String)

object LinkPeek {
    const val ID_PREFIX = "peek-"
    const val LINGER_MILLIS = 240L
    private val peekableSchemes = setOf("http", "https")

    fun isPeekId(id: String): Boolean = id.startsWith(ID_PREFIX)

    fun peekableLink(target: PressTarget, inPeek: Boolean): String? {
        if (inPeek) return null
        val link = when (target) {
            is PressTarget.Link -> target.url
            is PressTarget.Image -> target.linkUrl
        } ?: return null
        val scheme = link.substringBefore(':', missingDelimiterValue = "").trim().lowercase()
        return link.takeIf { scheme in peekableSchemes }
    }

    fun opens(sourceTabId: String, selectedId: String?, browsing: Boolean): Boolean =
        browsing && selectedId == sourceTabId && !isPeekId(sourceTabId)

    fun keepsOpen(sourceTabId: String, selectedId: String?, tabIds: Set<String>, browsing: Boolean): Boolean =
        browsing && selectedId == sourceTabId && sourceTabId in tabIds

    fun keepsOpenOnShow(sourceTabId: String, shownTabId: String): Boolean = sourceTabId == shownTabId

    fun promotion(peekedUrl: String, sourceTabId: String, isPrivate: Boolean, pageUrl: String?, pageTitle: String?): PeekPromotion =
        PeekPromotion(
            url = pageUrl?.takeIf { it.isNotBlank() } ?: peekedUrl,
            title = pageTitle?.trim()?.takeIf { it.isNotEmpty() },
            isPrivate = isPrivate,
            after = sourceTabId,
        )

    fun popupParent(openerId: String, peekSourceTabId: String?): String =
        if (isPeekId(openerId) && peekSourceTabId != null) peekSourceTabId else openerId
}
