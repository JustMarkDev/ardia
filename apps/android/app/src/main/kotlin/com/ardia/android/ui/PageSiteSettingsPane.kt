package com.ardia.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import com.ardia.android.browse.Browser
import com.ardia.android.browse.ElementZapController
import com.ardia.android.theme.MaterialType
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.browser.PageState
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Spacing
import com.ardia.mobile.Tab
import com.ardia.phone.SiteCapability

enum class PageMenuPane { Main, Site }

@Composable
fun PageSiteSettingsPane(
    browser: Browser,
    tab: Tab,
    page: Page?,
    state: PageState,
    back: () -> Unit,
    dismiss: (() -> Unit) -> Unit,
    note: String?,
    feedback: (String) -> Unit,
) {
    val url = state.url ?: tab.url
    val blocking by browser.blocking.overview.collectAsState()
    val grants by browser.sitePermissions.grants.collectAsState()
    val siteGrants = remember(grants, url) { browser.sitePermissions.grantsFor(url) }
    val dark = rememberAdaptiveDark(browser, url, tab.isPrivate)
    val (host, hiddenCount) = rememberHiddenCount(browser, url)
    val isWeb = BrowserUrl.isWeb(url)
    Column(Modifier.fillMaxWidth()) {
        PaneHeader(PageMenuWords.SITE_SETTINGS, note ?: shownHost(url), back)
        MenuGroup {
            if (blocking.isEnabled && page != null && isWeb) {
                item {
                    MenuSwitchRow(ArdiaSymbols.handRaisedFill, "Content Blockers", browser.blocking.blockersEnabled(url, tab.isPrivate)) { enabled ->
                        browser.blocking.setBlockersEnabled(url, enabled, tab.isPrivate)?.let { message ->
                            feedback(message)
                            page.reload()
                        }
                    }
                }
            }
            item { MenuSwitchRow(ArdiaSymbols.laptopcomputer, "Desktop Site", state.isDesktopSite) { page?.setDesktopSite(it) } }
            item { ZoomRow(state.pageZoom, onOut = { page?.zoomOut() }, onIn = { page?.zoomIn() }, onReset = { page?.setPageZoom(1.0) }) }
        }
        if (dark.offered) {
            MenuGroup {
                item { MenuSwitchRow(ArdiaSymbols.moonFill, PageMenuWords.ADAPTIVE_DARK, dark.on, dark::set) }
                if (dark.overridden) item { MenuRow(ArdiaSymbols.arrowUturnBackward, PageMenuWords.RESET_DEFAULT, onClick = dark::reset) }
            }
        }
        if (host != null && page != null) {
            MenuGroup {
                item { DetailRow(ArdiaSymbols.squareOnSquareDashed, PageMenuWords.HIDDEN_ITEMS, hiddenCount.toString()) }
                if (hiddenCount > 0) {
                    item {
                        MenuRow(ArdiaSymbols.squareOnSquare, PageMenuWords.showHidden(hiddenCount)) {
                            ElementZapController.of(browser).showHidden(host, page)
                            feedback(PageMenuWords.HIDDEN_SHOWN)
                        }
                    }
                }
                item { MenuRow(ArdiaSymbols.eraserFill, PageMenuWords.HIDE_ITEMS) { dismiss { ElementZapController.of(browser).start(page) } } }
            }
        }
        if (siteGrants.isNotEmpty()) {
            MenuGroup {
                siteGrants.forEach { grant ->
                    grant.permissions.sortedBy { it.ordinal }.forEach { capability ->
                        item {
                            RevokeRow(capabilityIcon(capability), SitePermissionWords.name(capability)) {
                                if (browser.sitePermissions.revoke(grant.origin, capability)) feedback("${SitePermissionWords.name(capability)} Revoked")
                            }
                        }
                    }
                }
            }
        }
        MenuGroup {
            item { NavRow(ArdiaSymbols.gearshape, PageMenuWords.ALL_SITE_SETTINGS) { dismiss(browser::openSettings) } }
        }
    }
}

private fun capabilityIcon(capability: SiteCapability): ImageVector = when (capability) {
    SiteCapability.Camera -> ArdiaSymbols.checkmarkShieldFill
    SiteCapability.Microphone -> ArdiaSymbols.micFill
    SiteCapability.Location -> ArdiaSymbols.globe
}

@Composable
internal fun PaneHeader(title: String, subtitle: String, back: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(start = Spacing.tight, end = Spacing.page, top = Spacing.page, bottom = Spacing.tight),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.hairline),
    ) {
        BarIconButton(ArdiaSymbols.chevronLeft, "Back", back)
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialType.titleMedium, color = scheme.onSurface, modifier = Modifier.semantics { heading() })
            if (subtitle.isNotEmpty()) Text(subtitle, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
internal fun NavRow(vector: ImageVector, title: String, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = Bar.field + Spacing.tight).padding(horizontal = Spacing.page),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.page),
    ) {
        Symbol(vector, tint = scheme.onSurfaceVariant)
        Text(title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface)
        Symbol(ArdiaSymbols.chevronRight, tint = scheme.onSurfaceVariant)
    }
}

@Composable
private fun DetailRow(vector: ImageVector, title: String, detail: String) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().heightIn(min = Bar.field + Spacing.tight).padding(horizontal = Spacing.page),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.page),
    ) {
        Symbol(vector, tint = scheme.onSurfaceVariant)
        Text(title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface)
        Text(detail, style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
    }
}

@Composable
private fun RevokeRow(vector: ImageVector, title: String, revoke: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().heightIn(min = Bar.field + Spacing.tight).padding(start = Spacing.page, end = Spacing.hairline),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.page),
    ) {
        Symbol(vector, tint = scheme.onSurfaceVariant)
        Text(title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface)
        TextButton(onClick = revoke) { Text(PageMenuWords.REVOKE, color = scheme.error) }
    }
}
