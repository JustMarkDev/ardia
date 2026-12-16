package com.ardia.android.ui

import android.app.Activity
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import com.ardia.android.ArdiaRustApp
import com.ardia.android.Launch
import com.ardia.android.browse.Browser
import com.ardia.android.browse.Surface
import com.ardia.android.reading.ReadingOverlays
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.theme.ArdiaRustTheme
import com.ardia.android.theme.LocalAppDark
import com.ardia.android.theme.MaterialType
import com.ardia.android.theme.SyncedLook
import com.ardia.android.theme.ThemeChoice
import com.ardia.android.theme.appearanceOf
import com.ardia.browser.PageRequest
import com.ardia.design.ArdiaLogoMark
import com.ardia.design.LocalReduceMotion
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue

@Composable
fun AppRoot(app: ArdiaRustApp, chooseFiles: (PageRequest) -> Unit) {
    val launch by app.launch.collectAsState()
    when (val state = launch) {
        Launch.Opening -> ArdiaRustTheme(ThemeChoice(null, null, "system")) { Opening() }
        is Launch.Failed -> ArdiaRustTheme(ThemeChoice(null, null, "system")) { OpenFailed(state.reason, app::open) }
        is Launch.Ready -> BrowserRoot(state.browser, chooseFiles)
    }
}

@Composable
private fun Opening() {
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface), contentAlignment = Alignment.Center) {
        ArdiaLogoMark(Modifier.size(96.dp))
    }
}

@Composable
private fun OpenFailed(reason: String, retry: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().background(scheme.surface).padding(32.dp), verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically), horizontalAlignment = Alignment.CenterHorizontally) {
        Text("Ardia couldn’t open its data", style = MaterialType.titleLarge, color = scheme.onSurface, textAlign = TextAlign.Center)
        Text(reason, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        Button(onClick = retry) { Text("Try Again") }
    }
}

@Composable
private fun themeChoice(browser: Browser): ThemeChoice {
    val values by browser.store.settingValues.collectAsState()
    return remember(values) { appearanceOf(values) }
}

@Composable
private fun syncedLook(browser: Browser): SyncedLook? {
    val view = syncedView(syncStateOf(rememberAndroidSync())) ?: return null
    val snapshot by browser.snapshot.collectAsState()
    val space = shownProfile(view, snapshot.spaces)
    val appearance = view.look?.appearance
    return remember(space, appearance) { SyncedLook(space, appearance) }
}

@Composable
private fun BrowserRoot(browser: Browser, chooseFiles: (PageRequest) -> Unit) {
    val choice = themeChoice(browser)
    val synced = syncedLook(browser)
    val surface by browser.surface.collectAsState()
    val incognito by browser.incognito.collectAsState()
    val selected by browser.selectedTab.collectAsState()
    val page by browser.shownPage.collectAsState()
    val search by browser.search.collectAsState()
    val searchProgress = remember(search?.serial) { Animatable(0f) }
    val library by browser.library.collectAsState()
    val archive by browser.archiveOpen.collectAsState()
    val settingsOpen by browser.settingsOpen.collectAsState()
    val pageMenu by browser.pageMenuOpen.collectAsState()
    val linkMenu by browser.linkMenu.collectAsState()
    val peek by browser.peek.collectAsState()
    val peekRequest = peek?.page?.request?.collectAsState()?.value
    val reader by browser.reading.reader.collectAsState()
    val research by browser.reading.research.collectAsState()
    val summary by browser.reading.summary.collectAsState()
    val barCollapsed by browser.barCollapsed.collectAsState()
    val values by browser.store.settingValues.collectAsState()
    val onboarded = (values[SettingKey.FINISHED_ONBOARDING] as? SettingValue.Bool)?.v1 ?: false
    val request = page?.request?.collectAsState()?.value
    val pageTone = page?.state?.collectAsState()?.value?.let { it.themeColor ?: it.backgroundColor }
    val fullscreen = page?.fullscreen?.collectAsState()?.value
    val privateContext = when (surface) {
        Surface.Browsing -> selected?.isPrivate == true
        else -> incognito
    }
    val snackbar = remember { SnackbarHostState() }
    val dismissedCertificates = rememberDismissedCertificates()
    LaunchedEffect(browser) {
        withFrameNanos {}
        NativeTelemetry.reportFirstFrame()
    }
    LaunchedEffect(browser) { browser.notices.collect { snackbar.showSnackbar(it) } }
    LaunchedEffect(browser) { browser.downloads.finished.collect { snackbar.showSnackbar("Downloaded $it") } }
    ArdiaRustTheme(choice, synced, incognito = privateContext, pageTone = pageTone.takeIf { surface == Surface.Browsing }) {
        val scheme = MaterialTheme.colorScheme
        val dark = LocalAppDark.current
        val covered = settingsOpen || library != null || archive || !onboarded
        val browsing = surface == Surface.Browsing
        val readingCovers = research != null || (browsing && page != null && (reader?.pageId == page?.id || summary?.pageId == page?.id))
        val pageCovers = browsing && (pageMenu || fullscreen != null || request != null || peek != null)
        val miniPlayer = rememberMiniPlayer(browser, covered || search != null || linkMenu != null || readingCovers || pageCovers)
        val under = when {
            covered -> null
            surface == Surface.Browsing -> pageTone?.let { Color(it) } ?: scheme.surface
            else -> scheme.surface
        }
        SystemBarInk(lightIcons = under?.let { it.luminance() < 0.5f } ?: dark)
        Box(Modifier.fillMaxSize().background(scheme.surface).then(if (covered) Modifier.clearAndSetSemantics {} else Modifier)) {
            AnimatedContent(
                targetState = surface,
                modifier = if (browsing && peek != null) Modifier.clearAndSetSemantics {} else Modifier,
                transitionSpec = { fadeIn(tween(150, easing = EmphasizedDecelerate)) togetherWith fadeOut(tween(100, easing = EmphasizedAccelerate)) },
                label = "surface",
            ) { shown ->
                when (shown) {
                    Surface.Browsing -> BrowsingSurface(browser, page, miniPlayer)
                    Surface.Deck -> TabDeck(browser)
                    Surface.Start -> StartScreen(browser, searchProgress.asState())
                }
            }
            MiniPlayerHost(browser, miniPlayer, surface)
            PeekLayer(browser, browsing)
            search?.let { SearchSheet(browser, it, searchProgress) }
            val tab = selected
            if (pageMenu && tab != null && surface == Surface.Browsing) PageMenuSheet(browser, tab, page)
            linkMenu?.let { LinkMenuSheet(browser, it) }
            if (request != null && surface == Surface.Browsing) PageRequestDialog(request, chooseFiles)
            if (request == null && surface == Surface.Browsing && !covered) page?.let { UntrustedCertificatePrompt(it, dismissedCertificates) }
            if (peekRequest != null && surface == Surface.Browsing) PageRequestDialog(peekRequest, chooseFiles)
            if (peekRequest == null && surface == Surface.Browsing && !covered) peek?.page?.let { UntrustedCertificatePrompt(it, dismissedCertificates) }
            DownloadConfirmHost(browser)
            ReadingOverlays(browser.reading, page, browsing = surface == Surface.Browsing)
            SnackbarHost(
                snackbar,
                modifier = Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.navigationBars).padding(bottom = Bar.height + Bar.inset * 2 + miniPlayerRoom(miniPlayer, surface, barCollapsed)),
            ) { Snackbar(it) }
        }
    }
    ArdiaRustTheme(choice, synced) {
        Box(Modifier.fillMaxSize()) {
            BrowserOverlay(visible = archive) { ArchiveScreen(browser) }
            BrowserOverlay(visible = library != null) {
                val lastSection = remember { mutableStateOf(library) }
                library?.let { section -> SideEffect { lastSection.value = section } }
                (library ?: lastSection.value)?.let { LibraryScreen(browser, it) }
            }
            BrowserOverlay(visible = settingsOpen) { SettingsScreen(browser) }
            NativeOnboarding(browser, visible = !onboarded)
        }
    }
}

@Composable
internal fun BrowserOverlay(visible: Boolean, content: @Composable () -> Unit) {
    val reduceMotion = LocalReduceMotion.current
    val enter = fadeIn(BrowserMotion.fade.spec())
    val exit = fadeOut(BrowserMotion.fade.spec())
    AnimatedVisibility(
        visible = visible,
        enter = if (reduceMotion) enter else slideInHorizontally(BrowserMotion.reveal.spec()) { it / 6 } + enter,
        exit = if (reduceMotion) exit else slideOutHorizontally(BrowserMotion.fade.spec()) { it / 6 } + exit,
    ) {
        Box(
            Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.surface)
                .then(if (visible) Modifier else Modifier.clearAndSetSemantics {})
                .pointerInput(visible) {
                    awaitPointerEventScope {
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            if (!visible) event.changes.forEach { it.consume() }
                        }
                    }
                },
        ) { content() }
    }
}

@Composable
private fun SystemBarInk(lightIcons: Boolean) {
    val view = LocalView.current
    SideEffect {
        val window = (view.context as? Activity)?.window ?: return@SideEffect
        val controller = WindowCompat.getInsetsController(window, view)
        controller.isAppearanceLightStatusBars = !lightIcons
        controller.isAppearanceLightNavigationBars = !lightIcons
    }
}
