package com.ardia.android.ui

import android.provider.Settings
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.SearchOrigin
import com.ardia.android.theme.LocalAppDark
import com.ardia.android.theme.LocalMaterialDesign
import com.ardia.android.theme.LocalShownTheme
import com.ardia.design.ArdiaSymbols
import com.ardia.design.LocalProfileLook
import com.ardia.design.LookRgb
import com.ardia.design.LocalReduceMotion
import com.ardia.design.ProfileLook
import com.ardia.design.Spacing
import com.ardia.design.SwiftEasing
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.StoredTheme
import com.ardia.mobile.TabSpaces
import com.ardia.mobile.ViewProfile
import com.ardia.mobile.spaceTheme
import kotlinx.coroutines.launch
import com.ardia.design.Corners

private data class StartLeading(val glyph: ImageVector, val label: String, val onPress: () -> Unit)

@Composable
fun StartScreen(browser: Browser) {
    val incognito by browser.incognito.collectAsState()
    val snapshot by browser.snapshot.collectAsState()
    val search by browser.search.collectAsState()
    val values by browser.store.settingValues.collectAsState()
    val syncState = syncStateOf(rememberAndroidSync())
    val view = syncedView(syncState)
    val spaces = view?.profiles.orEmpty()
    val shownSpace = shownProfile(view, snapshot.spaces)
    val colorChoice = (values[SettingKey.COLOR] as? SettingValue.Text)?.v1
    val appLook = LocalProfileLook.current
    val dark = LocalAppDark.current
    val scheme = MaterialTheme.colorScheme
    val material = LocalMaterialDesign.current
    val shownTheme = LocalShownTheme.current
    val startStore = rememberStartPreferences()
    val startPreferences by startStore.current.collectAsState()
    val backdropLook = remember(startPreferences.backdropPreset) { startPreferences.backdropPreset?.let(ProfileLook::of) }
    val spaceThemes = remember(spaces, dark) { spaces.associate { space -> space.syncId to space.theme?.let { spaceTheme(it, dark) } } }
    val themeOf = { space: ViewProfile? ->
        when {
            material || incognito || backdropLook != null -> null
            colorChoice != null || space == null -> shownTheme
            else -> spaceThemes[space.syncId]
        }
    }
    val useBackdrop = !incognito && backdropLook != null
    val gradientOf = { look: ProfileLook, theme: StoredTheme? ->
        when {
            useBackdrop -> startGradient(look, dark, false)
            material -> listOf(scheme.surface, if (incognito) scheme.surface else scheme.surfaceContainerLow)
            theme != null -> theme.backdrop.mapNotNull { LookRgb.parse(it)?.color }.let { if (it.size == 1) it + it else it }.ifEmpty { startGradient(look, dark, incognito) }
            else -> startGradient(look, dark, incognito)
        }
    }
    val reduceMotion = rememberStartReduceMotion()
    val searching = search != null
    val hasTabs = if (incognito) snapshot.privates.isNotEmpty() else snapshot.open.any { !it.isPrivate }
    var spacesOpen by rememberSaveable { mutableStateOf(false) }
    var customizing by rememberSaveable { mutableStateOf(false) }
    var airTrafficOpen by rememberSaveable { mutableStateOf(false) }
    val spacesRequested by browser.syncedSpacesRequested.collectAsState()
    StartHomeEffect(browser, startPreferences, active = !incognito && !searching && !spacesRequested && !spacesOpen && !airTrafficOpen && !customizing)
    LaunchedEffect(spacesRequested) {
        if (spacesRequested) {
            spacesOpen = true
            browser.consumeSpacesRequest()
        }
    }
    val shown by animateFloatAsState(
        targetValue = if (searching) 0f else 1f,
        animationSpec = if (reduceMotion) tween(StartLayout.REDUCED_MS, easing = SwiftEasing.easeOut) else tween(StartLayout.RISE_MS, easing = Emphasized),
        label = "startShown",
    )
    val lookOf = { space: ViewProfile? -> backdropLook ?: space?.let { spaceLook(colorChoice, it) } ?: appLook }
    val leading = when {
        hasTabs -> StartLeading(StartGlyphs.tabs, "Tabs", browser::showDeck)
        syncState?.isEnabled == true -> StartLeading(StartGlyphs.laptop, "Spaces") { spacesOpen = true }
        else -> StartLeading(StartGlyphs.archive, "Archive", browser::openArchive)
    }
    BoxWithConstraints(Modifier.fillMaxSize().testTag("startPage")) {
        val navigationInset = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
        val barCenter = StartLayout.barCenterFromBottom(navigationInset)
        val barTop = maxHeight - barCenter - StartLayout.control / 2
        val paged = spaces.size > 1
        val pager = rememberPagerState(initialPage = spaces.indexOfFirst { it.syncId == shownSpace?.syncId }.coerceAtLeast(0)) { spaces.size }
        val currentSpace = if (paged) spaces.getOrNull(pager.currentPage) else shownSpace
        val stops = gradientOf(lookOf(currentSpace), themeOf(currentSpace))
        if (paged) {
            SpacePager(browser, spaces, shownSpace, pager, searching, themeOf) { gradientOf(lookOf(it), themeOf(it)) }
        } else {
            StartBackdrop(stops, themeOf(currentSpace), Modifier.fillMaxSize())
        }
        val plate = if (material && !useBackdrop) scheme.surfaceContainerHigh else startPlate(stops, dark, incognito)
        val ink = if (material && !useBackdrop) scheme.onSurface else startInk(dark, incognito)
        val obscured = searching || spacesOpen || airTrafficOpen
        val shelfMax = maxHeight * SHELF_SHARE
        Column(
            Modifier
                .fillMaxWidth()
                .height(barTop)
                .hiddenWhile(obscured)
                .graphicsLayer {
                    alpha = shown
                    val scale = if (reduceMotion) 1f else StartLayout.CONTENT_SCALE + (1f - StartLayout.CONTENT_SCALE) * shown
                    scaleX = scale
                    scaleY = scale
                },
        ) {
            Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                StartMark(
                    incognito = incognito,
                    ink = ink,
                    reduceMotion = reduceMotion,
                    enabled = !obscured,
                    onOpen = browser::newTab,
                )
            }
            if (!incognito) StartShelf(browser, startPreferences, shownSpace, plate, ink, Modifier.fillMaxWidth().heightIn(max = shelfMax).padding(bottom = Spacing.page))
        }
        if (!incognito) {
            StartCustomizeButton(
                plate,
                ink,
                Modifier.align(Alignment.TopEnd).windowInsetsPadding(WindowInsets.statusBars).padding(Spacing.page).hiddenWhile(obscured).graphicsLayer { alpha = shown },
            ) { if (!obscured) customizing = true }
        }
        StartButtons(
            browser = browser,
            leading = leading,
            plate = plate,
            ink = ink,
            incognito = incognito,
            canReopen = snapshot.canReopen,
            searching = obscured,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(bottom = barCenter - StartLayout.control / 2)
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                .padding(horizontal = StartLayout.side)
                .widthIn(max = StartLayout.maxBarWidth)
                .fillMaxWidth()
                .hiddenWhile(obscured)
                .graphicsLayer { alpha = shown },
        )
        AnimatedVisibility(
            visible = spacesOpen,
            enter = slideInHorizontally(tween(300, easing = EmphasizedDecelerate)) { it / 4 } + fadeIn(tween(150)),
            exit = slideOutHorizontally(tween(200, easing = EmphasizedAccelerate)) { it / 4 } + fadeOut(tween(150)),
        ) {
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface).blockUnderneath()) {
                SyncedSpacesScreen(browser) { spacesOpen = false }
            }
        }
        if (customizing) StartCustomizeSheet(startStore, onAirTraffic = { customizing = false; airTrafficOpen = true }) { customizing = false }
        AnimatedVisibility(
            visible = airTrafficOpen,
            enter = slideInHorizontally(tween(300, easing = EmphasizedDecelerate)) { it / 4 } + fadeIn(tween(150)),
            exit = slideOutHorizontally(tween(200, easing = EmphasizedAccelerate)) { it / 4 } + fadeOut(tween(150)),
        ) {
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface).blockUnderneath()) {
                AirTrafficPane(browser) { airTrafficOpen = false }
            }
        }
    }
}

@Composable
private fun SpacePager(
    browser: Browser,
    spaces: List<ViewProfile>,
    shownSpace: ViewProfile?,
    pager: PagerState,
    searching: Boolean,
    themeOf: (ViewProfile) -> StoredTheme?,
    gradientOf: (ViewProfile) -> List<Color>,
) {
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val shownIndex = spaces.indexOfFirst { it.syncId == shownSpace?.syncId }.coerceAtLeast(0)
    val currentSpaces by rememberUpdatedState(spaces)
    val currentShown by rememberUpdatedState(shownSpace?.syncId)
    LaunchedEffect(shownIndex, spaces.size) {
        if (!pager.isScrollInProgress && pager.currentPage != shownIndex) pager.scrollToPage(shownIndex)
    }
    LaunchedEffect(pager) {
        snapshotFlow { pager.settledPage }.collect { page ->
            val space = currentSpaces.getOrNull(page) ?: return@collect
            if (space.syncId == currentShown) return@collect
            haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
            chooseSpace(browser, currentSpaces, space.syncId)
        }
    }
    val index = pager.currentPage.coerceIn(0, spaces.lastIndex)
    fun step(by: Int): Boolean {
        val to = index + by
        if (to !in spaces.indices) return false
        scope.launch { pager.animateScrollToPage(to) }
        return true
    }
    HorizontalPager(
        state = pager,
        modifier = Modifier
            .fillMaxSize()
            .semantics {
                contentDescription = "Space ${index + 1} of ${spaces.size}"
                stateDescription = spaces.getOrNull(index)?.name.orEmpty()
                customActions = listOf(
                    CustomAccessibilityAction("Next Space") { step(1) },
                    CustomAccessibilityAction("Previous Space") { step(-1) },
                )
            },
        key = { spaces[it].syncId },
        userScrollEnabled = !searching,
        beyondViewportPageCount = 1,
    ) { page ->
        StartBackdrop(gradientOf(spaces[page]), themeOf(spaces[page]), Modifier.fillMaxSize())
    }
}

@Composable
private fun StartBackdrop(stops: List<Color>, theme: StoredTheme?, modifier: Modifier) {
    if (theme != null) {
        ThemeDrawingBackdrop(theme, modifier)
        return
    }
    Box(
        modifier.drawWithCache {
            val brush = startGradientBrush(stops, size)
            onDrawBehind { drawRect(brush) }
        },
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun StartButtons(
    browser: Browser,
    leading: StartLeading,
    plate: Color,
    ink: Color,
    incognito: Boolean,
    canReopen: Boolean,
    searching: Boolean,
    modifier: Modifier,
) {
    val haptics = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    Row(
        modifier.height(StartLayout.control),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        StartCircle(leading.glyph, leading.label, plate, ink, enabled = !searching) {
            haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
            leading.onPress()
        }
        Box {
            val presses = remember { MutableInteractionSource() }
            val pressed by presses.collectIsPressedAsState()
            Box(
                Modifier
                    .size(StartLayout.plusWidth, StartLayout.control)
                    .searchAnchor(SearchOrigin.Start)
                    .clip(CircleShape)
                    .background(plate)
                    .combinedClickable(
                        interactionSource = presses,
                        indication = null,
                        enabled = !searching,
                        role = Role.Button,
                        onLongClickLabel = "More Options",
                        onLongClick = { menu = true },
                        onClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
                            browser.newTab()
                        },
                    )
                    .semantics { contentDescription = if (incognito) "New Incognito Tab" else "New Tab" },
                contentAlignment = Alignment.Center,
            ) {
                Symbol(StartGlyphs.add, size = StartLayout.plusGlyph, tint = ink, modifier = Modifier.graphicsLayer { alpha = if (pressed) StartLayout.GLYPH_PRESSED_ALPHA else 1f })
            }
            DropdownMenu(expanded = menu && !searching, onDismissRequest = { menu = false }, shape = Corners.field, containerColor = plusMenuFill()) {
                if (incognito) {
                    DropdownMenuItem(text = { Text("New Tab") }, leadingIcon = { Symbol(ArdiaSymbols.plus) }, onClick = { menu = false; browser.newRegularTab() })
                    DropdownMenuItem(text = { Text("New Incognito Tab") }, leadingIcon = { Symbol(ArdiaSymbols.eyes) }, onClick = { menu = false; browser.newTab() })
                } else {
                    DropdownMenuItem(text = { Text("New Incognito Tab") }, leadingIcon = { Symbol(ArdiaSymbols.eyes) }, onClick = { menu = false; browser.newIncognitoTab() })
                }
                if (canReopen) {
                    DropdownMenuItem(text = { Text("Reopen Closed Tab") }, leadingIcon = { Symbol(ArdiaSymbols.arrowUturnBackward) }, onClick = { menu = false; browser.reopenLastClosed() })
                }
            }
        }
        StartCircle(StartGlyphs.settings, "Settings", plate, ink, enabled = !searching, dot = rememberUpdateDot()) {
            haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
            browser.openSettings()
        }
    }
}

@Composable
private fun StartCircle(glyph: ImageVector, label: String, plate: Color, ink: Color, enabled: Boolean, dot: Boolean = false, onPress: () -> Unit) {
    val presses = remember { MutableInteractionSource() }
    val pressed by presses.collectIsPressedAsState()
    Box(
        Modifier
            .size(StartLayout.control)
            .clip(CircleShape)
            .background(plate)
            .clickable(interactionSource = presses, indication = null, enabled = enabled, role = Role.Button, onClick = onPress)
            .semantics { contentDescription = if (dot) "$label, $UPDATE_DOT_WORDS" else label },
        contentAlignment = Alignment.Center,
    ) {
        Symbol(glyph, size = StartLayout.circleGlyph, tint = ink, modifier = Modifier.graphicsLayer { alpha = if (pressed) StartLayout.GLYPH_PRESSED_ALPHA else 1f })
        if (dot) NoticeDot(Modifier.align(Alignment.TopEnd).offset(x = (-10).dp, y = 10.dp), described = false)
    }
}

private const val SHELF_SHARE = 0.55f

private fun Modifier.hiddenWhile(hidden: Boolean): Modifier = if (hidden) clearAndSetSemantics { } else this

private fun Modifier.blockUnderneath(): Modifier = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) {
            awaitPointerEvent().changes.forEach { it.consume() }
        }
    }
}

private fun spaceLook(colorChoice: String?, space: ViewProfile): ProfileLook =
    ProfileLook.forApp(colorChoice, syncEnabled = true, profileColor = space.color, profileThemeColors = space.theme?.colors.orEmpty(), profileDarkThemeColors = space.theme?.darkColors)

private fun chooseSpace(browser: Browser, spaces: List<ViewProfile>, id: String) {
    val fallback = spaces.firstOrNull { it.isDefault } ?: spaces.firstOrNull() ?: return
    runCatching { browser.store.tabs.setSpaces(TabSpaces(current = id, defaultId = fallback.syncId, known = spaces.map { it.syncId })) }
    browser.store.refreshTabs()
}

@Composable
private fun rememberStartReduceMotion(): Boolean {
    val context = LocalContext.current
    val asked = LocalReduceMotion.current
    val animationsOff = remember(context) { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    return asked || animationsOff
}
