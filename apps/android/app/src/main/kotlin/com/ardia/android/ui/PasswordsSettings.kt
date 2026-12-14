package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import com.ardia.android.ArdiaRustApp
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.logins.NativeLogins
import com.ardia.logins.PasswordsState
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal object PasswordsWords {
    const val title = "Passwords"
    const val autofill = "Fill Passwords from Your Desktop"
    const val fillFooter = "Only in Ardia, including private tabs. Requires biometrics or your screen lock."
    const val offerToSave = "Offer to Save Passwords"
    const val offerToSaveFooter = "Saved passwords sync to your desktop. No prompts in private tabs."
    const val clearNeverSaved = "Clear Never-Saved Sites"
    const val syncOffTitle = "Sync Is Off"
    const val syncOffDetail = "Turn on Sync to fill passwords saved on your desktop in Ardia’s tabs."
    const val setUpSync = "Set Up Sync"
    const val syncUnavailableDetail = "Passwords come from your desktop through Sync, which isn’t available in this build."
    const val unsupportedTitle = "Passwords Unavailable"
    const val unsupportedDetail = "Filling passwords from your desktop isn’t supported on this phone."
    const val unreadDetail = "Password settings aren’t available yet. If this continues, reopen Passwords to try again."
    const val leftTitle = "Passwords Are Still on This Phone"
    const val leftFooter = "Ardia couldn’t remove your desktop’s passwords from this phone. Removing them also turns off filling passwords from your desktop."
    const val leftAction = "Remove Passwords"
    const val leftOnPhone = "Passwords are still on this phone. Remove them below."
    const val saveFailed = "Ardia couldn’t save this setting, so filling is still off. Try again."
    const val offNotSaved = "Ardia couldn’t save this setting. Passwords stay off, and Ardia keeps trying to save it."
    const val needsScreenLock = "Set a screen lock on this phone to fill passwords."
    const val lockUnavailable = "Your fingerprint and screen lock can’t be checked right now. Try again later."

    fun neverSaved(count: Int): String = when (count) {
        0 -> ""
        1 -> "1 site is never offered."
        else -> "%,d sites are never offered.".format(java.util.Locale.US, count)
    }
}

internal enum class PasswordsView { Ready, SyncOff, Unread, Unsupported }

internal fun passwordsView(state: PasswordsState?, syncEnabled: Boolean, syncAvailable: Boolean): PasswordsView = when {
    syncEnabled && state?.supported == true -> PasswordsView.Ready
    !syncEnabled && (!syncAvailable || state?.supported != false) -> PasswordsView.SyncOff
    state == null -> PasswordsView.Unread
    else -> PasswordsView.Unsupported
}

internal fun passwordsReadyLine(state: PasswordsState): String = when {
    state.leftOnPhone -> PasswordsWords.leftOnPhone
    state.saveFailed -> PasswordsWords.saveFailed
    state.offNotSaved -> PasswordsWords.offNotSaved
    state.needsScreenLock -> PasswordsWords.needsScreenLock
    state.lockUnavailable -> PasswordsWords.lockUnavailable
    else -> ""
}

@Composable
internal fun PasswordsPane(syncOffered: Boolean, openSync: (() -> Unit)? = null) {
    val context = LocalContext.current
    val app = context.applicationContext
    val sync = (app as? ArdiaRustApp)?.sync?.collectAsState()?.value
    val syncEnabled = sync?.state?.collectAsState()?.value?.isEnabled == true
    val scope = rememberCoroutineScope()
    var state by remember { mutableStateOf<PasswordsState?>(null) }
    var removing by remember { mutableStateOf(false) }
    val latest = remember { AtomicLong() }
    val ask: (suspend () -> PasswordsState) -> Unit = { action ->
        val asked = latest.incrementAndGet()
        scope.launch {
            val read = runCatching { withContext(Dispatchers.IO) { action() } }.getOrNull()
            if (read != null && asked == latest.get()) state = read
        }
    }
    val changes by NativeLogins.changes.collectAsState()
    LaunchedEffect(changes, syncEnabled) { ask { NativeLogins.state(app) } }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { ask { NativeLogins.state(app) } }
    val shown = state
    val view = passwordsView(shown, syncEnabled, syncOffered)
    when {
        view == PasswordsView.Ready && shown != null -> {
            SettingsGroup(footer = PasswordsWords.fillFooter) {
                item {
                    SettingsToggleRow(PasswordsWords.autofill, on = shown.providerEnabled, detail = passwordsReadyLine(shown).ifEmpty { null }) { on ->
                        ask { NativeLogins.setEnabled(app, on) }
                    }
                }
            }
            if (shown.providerEnabled) {
                SettingsGroup(footer = listOf(PasswordsWords.offerToSaveFooter, PasswordsWords.neverSaved(shown.neverSaved)).filter { it.isNotEmpty() }.joinToString(" ")) {
                    item {
                        SettingsToggleRow(PasswordsWords.offerToSave, on = shown.offersToSave) { on ->
                            ask { NativeLogins.setOffersToSave(app, on) }
                        }
                    }
                    if (shown.neverSaved > 0) {
                        item {
                            SettingsButtonRow(PasswordsWords.clearNeverSaved) { ask { NativeLogins.clearNeverSaved(app) } }
                        }
                    }
                }
            }
        }
        view == PasswordsView.SyncOff && syncOffered && openSync != null -> {
            SettingsGroup(header = PasswordsWords.syncOffTitle, footer = PasswordsWords.syncOffDetail) {
                item { SettingsNavRow(PasswordsWords.setUpSync, onClick = openSync) }
            }
        }
        else -> SettingsEmptyState(
            title = if (view == PasswordsView.SyncOff) PasswordsWords.syncOffTitle else PasswordsWords.unsupportedTitle,
            message = when (view) {
                PasswordsView.SyncOff -> if (syncOffered) PasswordsWords.syncOffDetail else PasswordsWords.syncUnavailableDetail
                PasswordsView.Unread -> PasswordsWords.unreadDetail
                else -> PasswordsWords.unsupportedDetail
            },
        )
    }
    if (shown?.leftOnPhone == true) {
        SettingsGroup(header = PasswordsWords.leftTitle, footer = PasswordsWords.leftFooter) {
            item {
                SettingsButtonRow(PasswordsWords.leftAction, destructive = true, enabled = !removing, busy = removing) {
                    removing = true
                    val asked = latest.incrementAndGet()
                    scope.launch {
                        val read = runCatching { withContext(Dispatchers.IO) { NativeLogins.removeFromPhone(app) } }.getOrNull()
                        if (read != null && asked == latest.get()) state = read
                        removing = false
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsEmptyState(title: String, message: String) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .padding(start = 32.dp, end = 32.dp, top = 96.dp)
            .semantics(mergeDescendants = true) {
                heading()
                contentDescription = "$title. $message"
            },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Symbol(ArdiaSymbols.lockFill, size = 48.dp, tint = scheme.onSurfaceVariant)
        Text(title, style = MaterialType.titleMedium, color = scheme.onSurface, textAlign = TextAlign.Center)
        Text(message, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
}
