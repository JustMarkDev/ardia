package com.ardia.android.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.LinkMenu
import com.ardia.android.reading.ReadingMenuRows
import com.ardia.android.theme.MaterialType
import com.ardia.browser.Page
import com.ardia.browser.PageRequest
import com.ardia.browser.PageState
import com.ardia.browser.PageZoom
import com.ardia.browser.PressTarget
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.Tab
import kotlinx.coroutines.launch

fun copyLink(context: Context, url: String) {
    val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
    clipboard.setPrimaryClip(ClipData.newPlainText("Link", url))
}

fun shareLink(context: Context, url: String, title: String?) {
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_TEXT, url)
        if (!title.isNullOrBlank()) putExtra(Intent.EXTRA_SUBJECT, title)
    }
    context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PageMenuSheet(browser: Browser, tab: Tab, page: Page?) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    val state = page?.state?.collectAsState()?.value ?: PageState(url = tab.url, title = tab.title)
    val url = state.url ?: tab.url
    val blocking by browser.blocking.overview.collectAsState()
    val dismiss: (() -> Unit) -> Unit = { then ->
        scope.launch { sheet.hide() }.invokeOnCompletion {
            browser.closePageMenu()
            then()
        }
    }
    var feedback by remember { mutableStateOf<String?>(null) }
    ModalBottomSheet(
        onDismissRequest = browser::closePageMenu,
        sheetState = sheet,
        containerColor = scheme.surfaceContainerLow,
    ) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 12.dp)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 24.dp, end = 12.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        feedback ?: (state.title.ifBlank { tab.title }.ifBlank { shownHost(url) }),
                        style = if (feedback != null) MaterialType.titleMedium else MaterialType.bodyMedium,
                        color = if (feedback != null) scheme.primary else scheme.onSurface,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(shownHost(url), style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1)
                }
                BarIconButton(ArdiaSymbols.chevronLeft, "Back", { page?.goBack() }, enabled = state.canGoBack)
                BarIconButton(ArdiaSymbols.chevronRight, "Forward", { page?.goForward() }, enabled = state.canGoForward)
                if (state.isLoading) {
                    BarIconButton(ArdiaSymbols.xmark, "Stop Loading", { page?.stop() })
                } else {
                    BarIconButton(ArdiaSymbols.arrowClockwise, "Reload", { dismiss { page?.reload() } })
                }
                BarIconButton(ArdiaSymbols.star, "Add to Bookmarks", {
                    browser.addBookmark(tab)
                    feedback = "Bookmark Saved"
                }, enabled = !tab.isPrivate)
            }
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                TonalAction(ArdiaSymbols.docOnDoc, "Copy Link", Modifier.weight(1f)) {
                    copyLink(context, url)
                    feedback = "Link Copied"
                }
                TonalAction(ArdiaSymbols.squareAndArrowUp, "Share", Modifier.weight(1f)) {
                    dismiss { shareLink(context, url, state.title) }
                }
                TonalAction(ArdiaSymbols.textMagnifyingglass, "Find", Modifier.weight(1f)) {
                    dismiss(browser::startFind)
                }
            }
            MenuGroup {
                MenuRow(ArdiaSymbols.plus, if (tab.isPrivate) "New Incognito Tab" else "New Tab") { dismiss(browser::newTab) }
                if (!tab.isPrivate) MenuRow(ArdiaSymbols.eyes, "New Incognito Tab") { dismiss(browser::newIncognitoTab) }
                if (blocking.isEnabled && page != null && com.ardia.browser.BrowserUrl.isWeb(url)) {
                    MenuSwitchRow(ArdiaSymbols.handRaisedFill, "Content Blockers", browser.blocking.blockersEnabled(url, tab.isPrivate)) { enabled ->
                        browser.blocking.setBlockersEnabled(url, enabled, tab.isPrivate)?.let { message ->
                            feedback = message
                            page.reload()
                        }
                    }
                }
                MenuSwitchRow(ArdiaSymbols.laptopcomputer, "Desktop Site", state.isDesktopSite) { page?.setDesktopSite(it) }
                ZoomRow(state.pageZoom, onOut = { page?.zoomOut() }, onIn = { page?.zoomIn() }, onReset = { page?.setPageZoom(1.0) })
                MenuRow(ArdiaSymbols.arrowUpForwardAppFill, "Open in App") { dismiss { browser.openExternally(url) } }
                SendToDeviceRows(browser, tab, url, state.title.ifBlank { tab.title }, dismiss)
                ReadingMenuRows(browser.reading, page, dismiss)
            }
            MenuGroup {
                MenuRow(ArdiaSymbols.clockArrowCirclepath, "History") { dismiss { browser.openLibrary(com.ardia.android.browse.LibrarySection.History) } }
                MenuRow(ArdiaSymbols.folderFill, "Bookmarks") { dismiss { browser.openLibrary(com.ardia.android.browse.LibrarySection.Bookmarks) } }
                MenuRow(ArdiaSymbols.arrowDownCircleFill, "Downloads") { dismiss { browser.openLibrary(com.ardia.android.browse.LibrarySection.Downloads) } }
                MenuRow(ArdiaSymbols.gearshape, "Settings") { dismiss(browser::openSettings) }
            }
        }
    }
}

@Composable
private fun TonalAction(vector: ImageVector, label: String, modifier: Modifier, onClick: () -> Unit) {
    FilledTonalButton(onClick = onClick, modifier = modifier.heightIn(min = 72.dp), shape = RoundedCornerShape(20.dp)) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Symbol(vector, size = 22.dp)
            Text(label, style = MaterialType.labelMedium, maxLines = 1)
        }
    }
}

@Composable
fun MenuGroup(content: @Composable () -> Unit) {
    Column(
        Modifier
            .padding(horizontal = 16.dp, vertical = 6.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(MaterialTheme.colorScheme.surfaceContainer),
    ) { content() }
}

@Composable
fun MenuRow(vector: ImageVector, title: String, tint: Color = MaterialTheme.colorScheme.onSurface, enabled: Boolean = true, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, onClick = onClick)
            .heightIn(min = 56.dp)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Symbol(vector, tint = if (enabled) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.38f))
        Text(title, style = MaterialType.bodyLarge, color = if (enabled) tint else tint.copy(alpha = 0.38f))
    }
}

@Composable
private fun MenuSwitchRow(vector: ImageVector, title: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable { onChange(!on) }
            .heightIn(min = 56.dp)
            .padding(start = 16.dp, end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Symbol(vector, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
        Switch(checked = on, onCheckedChange = onChange)
    }
}

@Composable
private fun ZoomRow(zoom: Double, onOut: () -> Unit, onIn: () -> Unit, onReset: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 16.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Symbol(ArdiaSymbols.textformatSize, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text("Zoom", modifier = Modifier.weight(1f).padding(start = 8.dp), style = MaterialType.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
        BarIconButton(ArdiaSymbols.textformatSizeSmaller, "Zoom Out", onOut, enabled = PageZoom.previous(zoom) != null)
        TextButton(onClick = onReset) { Text("${(zoom * 100).toInt()}%", style = MaterialType.labelLarge) }
        BarIconButton(ArdiaSymbols.textformatSizeLarger, "Zoom In", onIn, enabled = PageZoom.next(zoom) != null)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LinkMenuSheet(browser: Browser, menu: LinkMenu) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    val target = menu.target
    val link = when (target) {
        is PressTarget.Link -> target.url
        is PressTarget.Image -> target.linkUrl
    }
    val privately = browser.tab(menu.tabId)?.isPrivate == true
    ModalBottomSheet(onDismissRequest = browser::dismissLinkMenu, containerColor = scheme.surfaceContainerLow) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 12.dp)) {
            Text(
                (target as? PressTarget.Link)?.text?.takeIf { it.isNotBlank() } ?: link ?: target.url,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                style = MaterialType.titleSmall,
                color = scheme.onSurface,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            MenuGroup {
                if (link != null) {
                    MenuRow(ArdiaSymbols.plus, if (privately) "Open in New Incognito Tab" else "Open in New Tab") { browser.openLink(link, privately, background = true) }
                    if (!privately) MenuRow(ArdiaSymbols.eyes, "Open in Incognito Tab") { browser.openLink(link, true, background = false) }
                    MenuRow(ArdiaSymbols.docOnDoc, "Copy Link") {
                        copyLink(context, link)
                        browser.dismissLinkMenu()
                    }
                    MenuRow(ArdiaSymbols.squareAndArrowUp, "Share Link") {
                        browser.dismissLinkMenu()
                        shareLink(context, link, null)
                    }
                }
                if (target is PressTarget.Image) {
                    MenuRow(ArdiaSymbols.globe, "Open Image in New Tab") { browser.openLink(target.url, privately, background = true) }
                    MenuRow(ArdiaSymbols.arrowDownCircleFill, "Download Image") {
                        browser.dismissLinkMenu()
                        browser.pageOf(menu.tabId)?.download(target.url)
                    }
                    MenuRow(ArdiaSymbols.docOnDoc, "Copy Image Link") {
                        copyLink(context, target.url)
                        browser.dismissLinkMenu()
                    }
                }
            }
        }
    }
}

@Composable
fun PageRequestDialog(request: PageRequest, onChooseFiles: (PageRequest) -> Unit) {
    val context = LocalContext.current
    val title = remember(request.id) { runCatching { request.title(context) }.getOrDefault(request.host) }
    when (val kind = request.kind) {
        is PageRequest.Kind.Alert -> AlertDialog(
            onDismissRequest = request::dismiss,
            title = { Text(title) },
            text = { Text(kind.message) },
            confirmButton = { TextButton(onClick = { request.answer(PageRequest.Answer.Accepted) }) { Text("OK") } },
        )
        is PageRequest.Kind.Confirm -> AlertDialog(
            onDismissRequest = request::dismiss,
            title = { Text(title) },
            text = { Text(kind.message) },
            confirmButton = { TextButton(onClick = { request.answer(PageRequest.Answer.Accepted) }) { Text("OK") } },
            dismissButton = { TextButton(onClick = request::dismiss) { Text("Cancel") } },
        )
        is PageRequest.Kind.Prompt -> {
            var text by remember(request.id) { mutableStateOf(kind.defaultText) }
            AlertDialog(
                onDismissRequest = request::dismiss,
                title = { Text(title) },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        if (kind.message.isNotBlank()) Text(kind.message)
                        OutlinedTextField(value = text, onValueChange = { text = it }, singleLine = true)
                    }
                },
                confirmButton = { TextButton(onClick = { request.answer(PageRequest.Answer.Text(text)) }) { Text("OK") } },
                dismissButton = { TextButton(onClick = request::dismiss) { Text("Cancel") } },
            )
        }
        is PageRequest.Kind.HttpAuthentication -> {
            var user by remember(request.id) { mutableStateOf("") }
            var password by remember(request.id) { mutableStateOf("") }
            AlertDialog(
                onDismissRequest = request::dismiss,
                title = { Text(title) },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        runCatching { request.message(context) }.getOrNull()?.let { Text(it) }
                        OutlinedTextField(value = user, onValueChange = { user = it }, singleLine = true, label = { Text("Username") })
                        OutlinedTextField(value = password, onValueChange = { password = it }, singleLine = true, label = { Text("Password") }, visualTransformation = PasswordVisualTransformation())
                    }
                },
                confirmButton = { TextButton(onClick = { request.answer(PageRequest.Answer.Credential(user, password)) }) { Text("Sign In") } },
                dismissButton = { TextButton(onClick = request::dismiss) { Text("Cancel") } },
            )
        }
        is PageRequest.Kind.Permission -> AlertDialog(
            onDismissRequest = request::dismiss,
            title = { Text(title) },
            confirmButton = { TextButton(onClick = { request.answer(PageRequest.Answer.Accepted) }) { Text("Allow") } },
            dismissButton = { TextButton(onClick = request::dismiss) { Text("Don’t Allow") } },
        )
        is PageRequest.Kind.OpenExternal -> AlertDialog(
            onDismissRequest = request::dismiss,
            title = { Text(title) },
            confirmButton = { TextButton(onClick = { request.answer(PageRequest.Answer.Accepted) }) { Text("Open") } },
            dismissButton = { TextButton(onClick = request::dismiss) { Text("Cancel") } },
        )
        is PageRequest.Kind.FileChooser -> androidx.compose.runtime.LaunchedEffect(request.id) { onChooseFiles(request) }
    }
}
