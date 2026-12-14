package com.ardia.android.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import com.ardia.android.ArdiaRustApp
import com.ardia.android.browse.Browser
import com.ardia.android.sync.AndroidSync
import com.ardia.android.system.IncomingLinks
import com.ardia.android.system.SystemSnapshots
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.browser.BrowserUrl
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.DeviceKind
import com.ardia.mobile.SyncView
import com.ardia.mobile.Tab
import com.ardia.mobile.TabSpaces
import com.ardia.mobile.ViewDevice
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

object SendToDevice {
    fun profileFor(view: SyncView, tab: Tab, spaces: TabSpaces?): String? =
        tab.spaceId?.takeIf { id -> view.profiles.any { it.syncId == id } } ?: shownProfile(view, spaces)?.syncId

    fun targets(view: SyncView?, tab: Tab, url: String, spaces: TabSpaces?): List<ViewDevice> {
        if (view == null || tab.isPrivate || !BrowserUrl.isWeb(url) || !IncomingLinks.fits(url)) return emptyList()
        return SystemSnapshots.receivers(view, profileFor(view, tab, spaces))
    }

    fun send(browser: Browser, sync: AndroidSync, scope: CoroutineScope, tab: Tab, url: String, title: String, device: ViewDevice) {
        val view = sync.state.value.view ?: return
        val profile = profileFor(view, tab, browser.store.snapshot.value.spaces) ?: return
        val window = NativeTelemetry.window()
        val name = device.name.ifBlank { if (device.kind == DeviceKind.MAC) "Mac" else "Phone" }
        scope.launch {
            val sent = sync.send(url, title.ifBlank { url }, device.id, profile)
            if (!sent) {
                browser.notice("Couldn’t Send to $name")
                return@launch
            }
            NativeTelemetry.countIn(Counted.TabsSent, window)
            browser.notice("Queued for $name")
        }
    }
}

data class SendTargets(val app: ArdiaRustApp, val sync: AndroidSync, val devices: List<ViewDevice>)

@Composable
fun rememberSendToDeviceTargets(browser: Browser, tab: Tab, url: String): SendTargets? {
    val context = LocalContext.current
    val app = context.applicationContext as? ArdiaRustApp ?: return null
    val sync = app.sync.collectAsState().value ?: return null
    val state by sync.state.collectAsState()
    val snapshot by browser.store.snapshot.collectAsState()
    val view = state.view?.takeIf { state.isEnabled }
    val devices = SendToDevice.targets(view, tab, url, snapshot.spaces)
    if (devices.isEmpty()) return null
    return SendTargets(app, sync, devices)
}

fun MenuGroupScope.sendToDeviceRows(browser: Browser, tab: Tab, url: String, title: String, targets: SendTargets?, dismiss: (() -> Unit) -> Unit) {
    if (targets == null) return
    val send = { device: ViewDevice -> dismiss { SendToDevice.send(browser, targets.sync, targets.app.scope, tab, url, title, device) } }
    if (targets.devices.size == 1) {
        item { MenuRow(ArdiaSymbols.paperplaneFill, "Send to ${targets.devices[0].name}") { send(targets.devices[0]) } }
        return
    }
    item {
        var expanded by remember { mutableStateOf(false) }
        Box {
            MenuRow(ArdiaSymbols.paperplaneFill, "Send to Device") { expanded = true }
            DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                targets.devices.forEach { device ->
                    DropdownMenuItem(
                        text = { Text(device.name) },
                        leadingIcon = { Symbol(if (device.kind == DeviceKind.MAC) ArdiaSymbols.laptopcomputer else ArdiaSymbols.iphone) },
                        onClick = {
                            expanded = false
                            send(device)
                        },
                    )
                }
            }
        }
    }
}
