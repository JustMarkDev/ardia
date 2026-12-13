package com.ardia.android.telemetry

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.ui.LocalSettingsInk
import com.ardia.android.ui.SettingsDivider
import com.ardia.android.ui.SettingsGroup
import com.ardia.android.ui.SettingsLayout
import com.ardia.android.ui.SettingsNavRow
import com.ardia.android.ui.SettingsToggleRow
import com.ardia.android.ui.SettingsType

@Composable
internal fun UsageSharingRows(browser: Browser, openWhatsSent: () -> Unit) {
    val values by browser.store.settingValues.collectAsState()
    SettingsToggleRow(TelemetryWords.toggle, NativeTelemetry.sharingOf(values), divider = true) { NativeTelemetry.setSharing(browser.store, it) }
    SettingsNavRow(TelemetryWords.whatsSent, onClick = openWhatsSent)
}

@Composable
internal fun WhatsSentPane() {
    val ink = LocalSettingsInk.current
    Text(
        TelemetryWords.summary,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp + SettingsLayout.rowInset),
        style = SettingsType.footnote,
        color = ink.secondary,
    )
    TelemetryWords.sections.forEachIndexed { index, section ->
        SettingsGroup(header = section.title, footer = if (index == TelemetryWords.sections.lastIndex) TelemetryWords.footnote else null) {
            section.items.forEachIndexed { at, item ->
                Text(
                    item.text,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = SettingsLayout.rowInset, vertical = 12.dp),
                    style = SettingsType.subheadline,
                    color = ink.label,
                )
                if (at < section.items.lastIndex) SettingsDivider()
            }
        }
    }
}
