package com.ardia.android.ui

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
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
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import com.ardia.android.ArdiaRustApp
import com.ardia.android.Launch
import com.ardia.android.browse.Browser
import com.ardia.android.browse.selected
import com.ardia.android.browse.Surface
import com.ardia.android.browse.parseTone
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import com.ardia.android.reading.ReadingOverlays
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.theme.ArdiaRustTheme
import com.ardia.android.theme.LocalAppDark
import com.ardia.android.theme.MaterialType
import com.ardia.android.theme.SyncedLook
import com.ardia.android.theme.ThemeChoice
import com.ardia.android.theme.appearanceOf
import com.ardia.android.theme.materialYouOn
import com.ardia.browser.PageRequest
import com.ardia.design.ArdiaLogoMark
import com.ardia.design.LocalReduceMotion
import com.ardia.design.Radius
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.Tab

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
    val snapshot by browser.snapshot.collectAsState()
    val selected = snapshot.selected()
    var previousSurface by remember(browser) { mutableStateOf(surface) }
    val deckTransition = rememberDeckTransitionController()
    var rootSize by remember { mutableStateOf(IntSize.Zero) }
    val density = LocalDensity.current
    val statusBarPx = WindowInsets.statusBars.getTop(density).toFloat()
    val navBarPx = WindowInsets.navigationBars.getBottom(density).toFloat()
    val shownPage by browser.shownPage.collectAsState()
    val page = shownPage?.takeIf { surface != Surface.Browsing || it.id == snapshot.selectedId }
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
    val rootPageChrome by remember(page) {
        page?.state?.map { Triple(it.themeColor ?: it.backgroundColor, it.hasBottomBar, it.trayBackground()) }?.distinctUntilChanged()
            ?: flowOf(Triple<Int?, Boolean, Int?>(null, false, null))
    }.collectAsState(initial = Triple<Int?, Boolean, Int?>(null, false, null))
    val pageTone = rootPageChrome.first ?: parseTone(selected?.themeColor)
    val fullscreen = page?.fullscreen?.collectAsState()?.value
    val privateContext = when (surface) {
        Surface.Browsing -> selected?.isPrivate == true
        else -> incognito
    }
    val snackbar = remember { SnackbarHostState() }
    val dismissedCertificates = rememberDismissedCertificates()
    var voicePrivate by rememberSaveable { mutableStateOf(false) }
    val voiceLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode != Activity.RESULT_OK) return@rememberLauncherForActivityResult
        val spoken = result.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.trim().orEmpty()
        if (spoken.isNotEmpty()) {
            browser.setIncognito(voicePrivate)
            browser.submit(spoken)
        }
    }
    val startVoiceSearch: () -> Unit = {
        voicePrivate = browser.incognito.value
        try {
            voiceLauncher.launch(
                Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                    putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                },
            )
        } catch (_: ActivityNotFoundException) {
            browser.notice("Voice search is unavailable")
        }
    }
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
        val overlayVisible = covered || search != null || linkMenu != null || readingCovers || pageCovers
        val miniPlayer = rememberMiniPlayer(browser, overlayVisible)
        val pageUnderStatus by remember(deckTransition, surface) {
            derivedStateOf {
                val activeDeck = deckTransition.active
                val deckProgress = deckTransition.currentProgress()
                when (activeDeck?.phase) {
                    DeckTransitionPhase.EnteringDeck -> deckProgress < 0.5f
                    DeckTransitionPhase.OpeningTab -> deckProgress <= 0.5f
                    DeckTransitionPhase.SettlingTab -> true
                    null -> surface == Surface.Browsing
                }
            }
        }
        val under = when {
            covered -> null
            pageUnderStatus -> pageTone?.let { Color(it) } ?: scheme.surface
            else -> scheme.surface
        }
        val lightIcons = under?.let { it.luminance() < 0.5f } ?: dark
        val docked = browsing && rootPageChrome.second
        val trayColor = (rootPageChrome.third ?: pageTone)?.let { Color(it) }
        val showTray = docked && !covered && !pageCovers && !readingCovers && search == null && linkMenu == null
        val reduceMotion = LocalReduceMotion.current
        val readerVisible = browsing && reader != null && reader?.pageId == page?.id
        if (!readerVisible) {
            RootSystemBarInk(under, scheme.surface, lightIcons, trayColor, showTray, reduceMotion)
        }
        Box(
            Modifier
                .fillMaxSize()
                .background(scheme.surface)
                .onSizeChanged { rootSize = it }
                .then(if (covered) Modifier.clearAndSetSemantics {} else Modifier),
        ) {
            if (previousSurface == Surface.Browsing && surface == Surface.Deck && !deckTransition.isEnteringDeck && !reduceMotion && rootSize.width > 0 && rootSize.height > 0) {
                val leavingTab = selected
                if (leavingTab != null && browser.visibleTabs(incognito).any { it.id == leavingTab.id }) {
                    val pageFrame = DeckRect(0f, 0f, rootSize.width.toFloat(), rootSize.height.toFloat())
                    val grid = (values[SettingKey.DECK_GRID] as? SettingValue.Bool)?.v1 == true
                    val (cardFrame, cardCornerDp, cardElevationDp) = if (grid) {
                        val g = TabGridGeometry.of(with(density) { rootSize.width.toDp().value }, with(density) { rootSize.height.toDp().value })
                        val tileW = with(density) { g.columnWidth.dp.toPx() }
                        val tileH = with(density) { g.faceHeight.dp.toPx() }
                        Triple(DeckRect((rootSize.width - tileW) / 2f, (rootSize.height - tileH) / 2f, tileW, tileH), g.corner, 6f)
                    } else {
                        val bandTop = statusBarPx + with(density) { (Bar.touchTarget + 8.dp + 20.dp).toPx() }
                        val bandBottom = rootSize.height - (navBarPx + with(density) { (Bar.inset + Bar.height + 16.dp).toPx() })
                        val g = DeckGeometry.of(rootSize.width.toFloat(), rootSize.height.toFloat(), bandTop, bandBottom, statusBarPx, density.density)
                        Triple(DeckRect(g.focusLeading, g.cardTop, g.cardWidth, g.cardHeight), Radius.field.value, 10f)
                    }
                    deckTransition.prepareEnterDeck(leavingTab, pageFrame, cardFrame, cardCornerDp, cardElevationDp)
                }
            } else if (surface == Surface.Start) {
                deckTransition.cancel()
            } else if (surface == Surface.Browsing && deckTransition.active != null && !deckTransition.isHandling(selected?.id)) {
                deckTransition.cancel()
            }
            SideEffect { previousSurface = surface }
            val activeTransition = deckTransition.active
            LaunchedEffect(activeTransition?.serial) {
                val current = activeTransition ?: return@LaunchedEffect
                deckTransition.syncTo(current)
                when (current.phase) {
                    DeckTransitionPhase.EnteringDeck -> {
                        deckTransition.progress.animateTo(1f, DeckTransitionController.MotionSpring)
                        deckTransition.finish(current.serial)
                    }
                    DeckTransitionPhase.OpeningTab -> {
                        deckTransition.progress.animateTo(0f, DeckTransitionController.MotionSpring)
                        deckTransition.markExpanded(current.serial)
                        awaitWebViewDrawn(browser.shownPage, current.tab.id)
                        deckTransition.overlayAlpha.animateTo(0f, DeckTransitionController.SettleFade)
                        deckTransition.finish(current.serial)
                    }
                    DeckTransitionPhase.SettlingTab -> Unit
                }
            }
            val openTabFromDeck: (Tab, DeckRect, Float, Float) -> Unit = { tab, cardFrame, cardCornerDp, cardElevationDp ->
                if (!reduceMotion && rootSize.width > 0 && rootSize.height > 0) {
                    val pageFrame = DeckRect(0f, 0f, rootSize.width.toFloat(), rootSize.height.toFloat())
                    deckTransition.startOpenTab(tab, pageFrame, cardFrame, cardCornerDp, cardElevationDp)
                }
                browser.showTab(tab.id)
            }
            Box(Modifier.fillMaxSize().then(if (browsing && peek != null) Modifier.clearAndSetSemantics {} else Modifier)) {
                if (surface == Surface.Browsing) {
                    BrowsingSurface(browser, page, miniPlayer, deckTransition, trayColor)
                }
                if (surface == Surface.Deck || deckTransition.keepDeckVisible) {
                    TabDeck(
                        browser = browser,
                        exiting = surface == Surface.Browsing,
                        overlayVisible = overlayVisible,
                        transition = deckTransition,
                        onOpenTab = openTabFromDeck,
                    )
                }
                AnimatedVisibility(
                    visible = surface == Surface.Start,
                    enter = fadeIn(tween(150, easing = EmphasizedDecelerate)),
                    exit = fadeOut(tween(100, easing = EmphasizedAccelerate)),
                ) {
                    StartScreen(browser, searchProgress.asState())
                }
            }
            MiniPlayerHost(browser, miniPlayer, surface)
            PeekLayer(browser, browsing)
            search?.let { SearchSheet(browser, it, searchProgress, startVoiceSearch) }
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
private fun RootSystemBarInk(
    under: Color?,
    fallbackSurface: Color,
    lightIcons: Boolean,
    trayColor: Color?,
    showTray: Boolean,
    reduceMotion: Boolean,
) {
    var lastTrayColor by remember { mutableStateOf(trayColor) }
    if (showTray) lastTrayColor = trayColor
    val trayAlpha by animateFloatAsState(
        targetValue = if (showTray) 1f else 0f,
        animationSpec = when {
            reduceMotion -> tween(0)
            showTray -> tween(240, easing = Emphasized)
            else -> tween(420, easing = FastOutSlowInEasing)
        },
        label = "trayInk",
    )
    val activeTrayColor = if (showTray) trayColor else lastTrayColor
    val navigationBackground = when {
        activeTrayColor == null || trayAlpha == 0f -> under
        showTray -> activeTrayColor
        else -> lerp(under ?: fallbackSurface, activeTrayColor, trayAlpha)
    }
    SystemBarInk(lightIcons, navigationBackground?.let { it.luminance() < 0.5f } ?: lightIcons)
}

@Composable
private fun SystemBarInk(lightIcons: Boolean, lightNavigationIcons: Boolean) {
    val view = LocalView.current
    var applied by remember(view) { mutableStateOf<Pair<Boolean, Boolean>?>(null) }
    SideEffect {
        if (applied == (lightIcons to lightNavigationIcons)) return@SideEffect
        val window = (view.context as? Activity)?.window ?: return@SideEffect
        val controller = WindowCompat.getInsetsController(window, view)
        controller.isAppearanceLightStatusBars = !lightIcons
        controller.isAppearanceLightNavigationBars = !lightNavigationIcons
        applied = lightIcons to lightNavigationIcons
    }
}
