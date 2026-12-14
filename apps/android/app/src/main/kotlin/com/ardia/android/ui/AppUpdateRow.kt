package com.ardia.android.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.unit.dp
import com.ardia.android.update.AppUpdates
import com.ardia.android.update.ReleaseCheck
import com.ardia.android.update.UpdateHandoff
import com.ardia.design.ArdiaSymbols
import kotlinx.coroutines.delay

private const val PROGRESS_POLL_MS = 1_000L

@Composable
internal fun rememberUpdateDot(): Boolean {
    val state by AppUpdates.state.collectAsState()
    return AppUpdates.dotShown(state)
}

@Composable
internal fun AppUpdateGroup() {
    val scheme = MaterialTheme.colorScheme
    val state by AppUpdates.state.collectAsState()
    val row = ReleaseCheck.updateRow(state.status, state.offer, state.handoff, state.progress)
    DisposableEffect(Unit) {
        AppUpdates.refreshShownDownload()
        val hidden = AppUpdates.showingUpdateRow()
        onDispose { hidden() }
    }
    LaunchedEffect(state.offer, state.status) {
        if (state.offer != null) AppUpdates.markUpdateSeen()
    }
    LaunchedEffect(state.handoff) {
        if (state.handoff != UpdateHandoff.Downloading) return@LaunchedEffect
        while (true) {
            AppUpdates.pollDownloadProgress()
            delay(PROGRESS_POLL_MS)
        }
    }
    SettingsGroup {
        item {
            SettingsNavRow(
                row.title,
                detail = row.detail,
                value = row.actionLabel,
                leading = { Symbol(ArdiaSymbols.arrowDownCircleFill, size = 22.dp, tint = scheme.primary) },
                onClick = AppUpdates::tapUpdateRow,
            )
        }
    }
}
