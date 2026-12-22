package com.ardia.android.browse

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

internal class IncognitoGate(private val separatesPrivatePages: () -> Boolean, private val refused: () -> Unit) {
    private val state = MutableStateFlow(false)
    val shown: StateFlow<Boolean> = state.asStateFlow()

    fun admits(isPrivate: Boolean): Boolean {
        if (!isPrivate || separatesPrivatePages()) return true
        refused()
        return false
    }

    fun show(on: Boolean): Boolean {
        val admitted = admits(on)
        state.value = on && admitted
        return admitted
    }

    companion object {
        const val NEEDS_WEBVIEW = "Update Android System WebView to use Incognito"
    }
}
