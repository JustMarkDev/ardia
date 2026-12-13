package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.ardia.design.ArdiaSymbols

internal object PasswordsWords {
    const val title = "Passwords"
    const val syncOffTitle = "Sync Is Off"
    const val syncUnavailableDetail = "Passwords come from your desktop through Sync, which isn’t available in this build."
    const val unsupportedTitle = "Passwords Unavailable"
    const val unsupportedDetail = "Filling passwords from your desktop isn’t supported in this version of Ardia."
}

internal enum class PasswordsView(val title: String, val detail: String) {
    SyncUnavailable(PasswordsWords.syncOffTitle, PasswordsWords.syncUnavailableDetail),
    Unsupported(PasswordsWords.unsupportedTitle, PasswordsWords.unsupportedDetail),
}

internal fun passwordsView(syncOffered: Boolean): PasswordsView =
    if (syncOffered) PasswordsView.Unsupported else PasswordsView.SyncUnavailable

@Composable
internal fun PasswordsPane(syncOffered: Boolean) {
    val view = passwordsView(syncOffered)
    SettingsEmptyState(view.title, view.detail)
}

@Composable
private fun SettingsEmptyState(title: String, message: String) {
    val ink = LocalSettingsInk.current
    Column(
        Modifier
            .fillMaxWidth()
            .padding(start = 24.dp, end = 24.dp, top = 64.dp)
            .semantics(mergeDescendants = true) {
                heading()
                contentDescription = "$title. $message"
            },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Symbol(ArdiaSymbols.lockFill, size = 44.dp, tint = ink.tertiary)
        Text(title, style = SettingsType.title3.copy(fontWeight = FontWeight.SemiBold), color = ink.label, textAlign = TextAlign.Center)
        Text(message, style = SettingsType.subheadline, color = ink.secondary, textAlign = TextAlign.Center)
    }
}
