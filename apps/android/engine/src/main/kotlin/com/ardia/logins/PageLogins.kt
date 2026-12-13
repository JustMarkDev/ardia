package com.ardia.logins

import android.content.Context
import android.webkit.WebView
import androidx.webkit.JavaScriptReplyProxy

class PageLogins(
    @Suppress("unused") private val context: Context,
    @Suppress("unused") private val isPrivate: Boolean,
    @Suppress("unused") private val committedUrl: () -> String?,
    @Suppress("unused") private val tabId: String,
) {
    var listensForCommits: Boolean = false

    fun heard(data: String?, frameOrigin: String, isMainFrame: Boolean, reply: JavaScriptReplyProxy, view: Any): Boolean = false

    fun navigated() = Unit

    fun committed(view: Any?) = Unit

    fun navigationEvent(started: Boolean) = Unit

    fun forget() = Unit

    fun documentStarted() = Unit

    fun finished(view: Any?) = Unit

    fun commitVisible(view: Any?) = Unit
}

object LoginStore {
    fun isolatedWorldsSupported(): Boolean = false
}

object PageLoginScript {
    class Installed(val navigationListener: Boolean)

    fun install(
        web: WebView,
        attached: () -> Boolean,
        heard: (String?, String, Boolean, JavaScriptReplyProxy) -> Unit,
        navigated: (started: Boolean) -> Unit,
        committed: () -> Unit,
    ): Installed? = null
}
