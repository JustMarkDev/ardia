package com.ardia.android.ui

import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings as SystemSettings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.Crossfade
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.dropShadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import com.ardia.android.R
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.shadow.Shadow
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import com.ardia.android.browse.Browser
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.SyncSettingsPage
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import kotlinx.coroutines.delay

private enum class OnboardingStep(val key: String) {
    Welcome("welcome"),
    Blocking("blocking"),
    DefaultBrowser("defaultBrowser"),
    Sync("sync"),
    AllSet("allSet");

    companion object {
        fun of(key: String?): OnboardingStep? = entries.firstOrNull { it.key == key }
    }
}

private object OnboardingLayout {
    val welcomeIcon = 104.dp
    val welcomeFrame = 5.dp
    val welcomeIconBottom = 24.dp
    val welcomeActionsTop = 24.dp
    val heroTile = 104.dp
    val heroGlyph = 50.dp
    val heroRadius = 28.dp
    val heroGap = 24.dp
    val illustrationInset = 16.dp
    val wordsTop = 20.dp
    val wordsInset = 32.dp
    val wordsGap = 12.dp
    val actionsTop = 24.dp
    val actionsInset = 24.dp
    val actionsBottom = 12.dp
    val actionsGap = 8.dp
    val minPage = 560.dp
    val minWidth = 320.dp
    val maxWidth = 640.dp
    val browserSheetRadius = 38.dp
    val browserSheetTop = 16.dp
    val browserSheetBottom = 12.dp
    val browserColumnGap = 24.dp
    val browserWordsGap = 8.dp
    val artInset = 32.dp
    val stepShift = 25.dp
    const val iconCorner = 0.225f
    const val sketchScale = 1.22f
}

private object OnboardingInk {
    val iconFrame = Color(0xFFF8F3E1)
    val plumTop = Color(0xFFC687A2)
    val plumBottom = Color(0xFFB67490)
    val scrim = Color(0x40000000)
}

private object OnboardingMotion {
    const val stepInMs = 200
    const val stepOutMs = 100
    const val reducedStepMs = 150
    const val closeMs = 150
    const val riseDelayMs = 50L
    const val riseMs = 360
    const val riseReducedMs = 300
    const val sheetStiffness = 305f
    const val reducedSheetInMs = 150
    const val reducedSheetOutMs = 100
    val easeOut = CubicBezierEasing(0f, 0f, 0.58f, 1f)
    const val tiltFrom = -18f
    const val tiltTravel = 12f
    const val tiltReduced = -6f
    const val scaleFrom = 0.7f
    val wordsRise = 16.dp
}

private object OnboardingWords {
    const val syncOffer = "Your Mac’s tabs, right here. End-to-end encrypted."
    const val syncConnected = "Your Mac’s tabs are here, end-to-end encrypted."
    const val connect = "Connect to Your Mac"
    const val sharingToggle = "Share anonymous usage stats"
    const val sharingNote = "Off unless you turn it on. Change it any time in Settings."
    const val setDefault = "Set as Default Browser"
    const val openDefaultApps = "Open Default Apps"
}

private data class ListToggle(val checked: Boolean, val onChange: (Boolean) -> Unit)

private data class ListRow(val title: String, val toggle: ListToggle? = null)

private data class DefaultBrowserStatus(val isDefault: Boolean, val canAsk: Boolean)

@Composable
fun NativeOnboarding(browser: Browser, visible: Boolean) {
    AnimatedVisibility(visible = visible, enter = EnterTransition.None, exit = fadeOut(tween(OnboardingMotion.closeMs))) {
        OnboardingFlow(browser)
    }
}

private fun shownSteps(offersSync: Boolean): List<OnboardingStep> =
    OnboardingStep.entries.filter { it != OnboardingStep.Sync || offersSync }

private fun restoredStep(raw: String?, offersSync: Boolean): OnboardingStep {
    val step = OnboardingStep.of(raw) ?: OnboardingStep.Welcome
    return if (step == OnboardingStep.Sync && !offersSync) OnboardingStep.AllSet else step
}

private fun nextStep(step: OnboardingStep, steps: List<OnboardingStep>): OnboardingStep? =
    OnboardingStep.entries.drop(step.ordinal + 1).firstOrNull { it in steps }

private fun previousStep(step: OnboardingStep, steps: List<OnboardingStep>): OnboardingStep? {
    val at = steps.indexOf(step)
    return if (at <= 0) null else steps[at - 1]
}

@Composable
private fun rememberReducedMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        SystemSettings.Global.getFloat(context.contentResolver, SystemSettings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
}

@Composable
private fun OnboardingFlow(browser: Browser) {
    val store = browser.store
    val sync = rememberAndroidSync()
    val reduced = rememberReducedMotion()
    val keyboard = LocalSoftwareKeyboardController.current
    val steps = shownSteps(sync != null)
    var step by rememberSaveable { mutableStateOf(restoredStep(store.text(SettingKey.ONBOARDING_STEP), sync != null)) }
    var forward by rememberSaveable { mutableStateOf(true) }
    var connecting by rememberSaveable { mutableStateOf(false) }
    var finished by remember { mutableStateOf(false) }
    LaunchedEffect(step) {
        keyboard?.hide()
        if (!finished) store.setText(SettingKey.ONBOARDING_STEP, step.key)
    }
    val finish: () -> Unit = {
        finished = true
        connecting = false
        store.set(SettingKey.ONBOARDING_STEP, SettingValue.Unset)
        store.setFlag(SettingKey.FINISHED_ONBOARDING, true)
    }
    val advance: () -> Unit = {
        val next = nextStep(step, steps)
        if (next == null) finish() else {
            forward = true
            step = next
        }
    }
    BackHandler(enabled = !finished && !connecting) {
        val previous = previousStep(step, steps)
        if (previous == null) finish() else {
            forward = false
            step = previous
        }
    }
    val scheme = MaterialTheme.colorScheme
    val shift = with(LocalDensity.current) { OnboardingLayout.stepShift.roundToPx() }
    Box(
        Modifier
            .fillMaxSize()
            .background(scheme.surface)
            .pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } },
    ) {
        AnimatedContent(
            targetState = step,
            transitionSpec = { stepTransition(forward, reduced, shift) },
            label = "onboardingStep",
        ) { shown ->
            Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.systemBars)) {
                when (shown) {
                    OnboardingStep.Welcome -> StepFrame { Welcome(reduced, advance) }
                    OnboardingStep.Blocking -> StepFrame { Blocking(browser, advance) }
                    OnboardingStep.DefaultBrowser -> StepFrame { DefaultBrowser(advance) }
                    OnboardingStep.Sync -> StepFrame { SyncStep(sync, advance) { connecting = true } }
                    OnboardingStep.AllSet -> StepFrame { AllSet(browser, finish) }
                }
            }
        }
        if (sync != null) ConnectSheet(sync, visible = connecting && step == OnboardingStep.Sync, reduced = reduced) { connecting = false }
    }
}

private fun stepTransition(forward: Boolean, reduced: Boolean, shift: Int): ContentTransform {
    if (reduced) {
        return fadeIn(tween(OnboardingMotion.reducedStepMs, easing = OnboardingMotion.easeOut)) togetherWith
            fadeOut(tween(OnboardingMotion.reducedStepMs, easing = OnboardingMotion.easeOut))
    }
    val direction = if (forward) 1 else -1
    val enter = slideInHorizontally(tween(OnboardingMotion.stepInMs, easing = EmphasizedDecelerate)) { direction * shift } +
        fadeIn(tween(OnboardingMotion.stepInMs, easing = EmphasizedDecelerate))
    val exit = slideOutHorizontally(tween(OnboardingMotion.stepOutMs, easing = EmphasizedAccelerate)) { -direction * shift } +
        fadeOut(tween(OnboardingMotion.stepOutMs, easing = EmphasizedAccelerate))
    return enter togetherWith exit
}

@Composable
private fun StepFrame(content: @Composable ColumnScope.() -> Unit) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val column = when {
            maxWidth <= OnboardingLayout.minWidth -> maxWidth
            else -> maxWidth.coerceIn(OnboardingLayout.minWidth, OnboardingLayout.maxWidth)
        }
        val height = if (maxHeight > OnboardingLayout.minPage) maxHeight else OnboardingLayout.minPage
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Column(Modifier.width(column).heightIn(min = height), content = content)
        }
    }
}

@Composable
private fun AppIconImage(side: Dp, modifier: Modifier = Modifier) {
    Image(
        painter = painterResource(R.drawable.start_app_icon),
        contentDescription = null,
        modifier = modifier.size(side).clip(RoundedCornerShape(side * OnboardingLayout.iconCorner)),
    )
}

@Composable
private fun Heading(text: AnnotatedString, style: TextStyle, modifier: Modifier = Modifier) {
    Text(
        text,
        modifier = modifier.fillMaxWidth().semantics { heading() },
        style = style.copy(fontWeight = FontWeight.Bold),
        color = MaterialTheme.colorScheme.onSurface,
        textAlign = TextAlign.Center,
    )
}

@Composable
private fun accented(before: String, accent: String, after: String): AnnotatedString {
    val ink = MaterialTheme.colorScheme.primary
    return buildAnnotatedString {
        append(before)
        withStyle(SpanStyle(color = ink)) { append(accent) }
        append(after)
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PrimaryAction(title: String, onClick: () -> Unit) {
    val size = ButtonDefaults.MediumContainerHeight
    Button(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = size),
        contentPadding = ButtonDefaults.contentPaddingFor(size),
    ) {
        Text(title, style = ButtonDefaults.textStyleFor(size), textAlign = TextAlign.Center)
    }
}

@Composable
private fun SecondaryAction(title: String, onClick: () -> Unit) {
    TextButton(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(title, textAlign = TextAlign.Center)
    }
}

@Composable
private fun Actions(top: Dp = OnboardingLayout.actionsTop, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier.fillMaxWidth().padding(start = OnboardingLayout.actionsInset, end = OnboardingLayout.actionsInset, top = top, bottom = OnboardingLayout.actionsBottom),
        verticalArrangement = Arrangement.spacedBy(OnboardingLayout.actionsGap),
        content = content,
    )
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun OnboardingList(rows: List<ListRow>) {
    val colors = ListItemDefaults.segmentedColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh)
    Column(
        Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap),
    ) {
        rows.forEachIndexed { index, row ->
            val shapes = ListItemDefaults.segmentedShapes(index = index, count = rows.size)
            val toggle = row.toggle
            if (toggle != null) {
                SegmentedListItem(
                    onClick = { toggle.onChange(!toggle.checked) },
                    shapes = shapes,
                    colors = colors,
                    modifier = Modifier.semantics {
                        role = Role.Switch
                        toggleableState = ToggleableState(toggle.checked)
                    },
                    trailingContent = { Switch(checked = toggle.checked, onCheckedChange = null) },
                    content = { Text(row.title) },
                )
            } else {
                SegmentedListItem(
                    shapes = shapes,
                    colors = colors,
                    content = { Text(row.title) },
                )
            }
        }
    }
}

@Composable
private fun ColumnScope.Page(
    title: AnnotatedString,
    subtitle: String,
    hero: ImageVector? = null,
    illustration: @Composable () -> Unit,
    actions: @Composable ColumnScope.() -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Spacer(Modifier.weight(1f))
    Column(
        Modifier.fillMaxWidth().padding(horizontal = OnboardingLayout.illustrationInset),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (hero != null) HeroTile(hero)
        illustration()
    }
    Spacer(Modifier.weight(1f))
    Column(
        Modifier.fillMaxWidth().padding(start = OnboardingLayout.wordsInset, end = OnboardingLayout.wordsInset, top = OnboardingLayout.wordsTop),
        verticalArrangement = Arrangement.spacedBy(OnboardingLayout.wordsGap),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Heading(title, MaterialType.headlineMedium)
        Crossfade(targetState = subtitle, animationSpec = tween(OnboardingMotion.closeMs), label = "onboardingSubtitle") { shown ->
            Text(shown, modifier = Modifier.fillMaxWidth(), style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        }
    }
    Actions(content = actions)
}

@Composable
private fun HeroTile(symbol: ImageVector) {
    val primary = MaterialTheme.colorScheme.primary
    Box(
        Modifier
            .padding(bottom = OnboardingLayout.heroGap)
            .size(OnboardingLayout.heroTile)
            .clip(RoundedCornerShape(OnboardingLayout.heroRadius))
            .background(primary.copy(alpha = 0.12f))
            .clearAndSetSemantics {},
        contentAlignment = Alignment.Center,
    ) {
        Symbol(symbol, size = OnboardingLayout.heroGlyph, tint = primary)
    }
}

@Composable
private fun ColumnScope.Welcome(reduced: Boolean, advance: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val appear = remember { Animatable(0f) }
    LaunchedEffect(appear) {
        if (reduced) {
            appear.animateTo(1f, tween(OnboardingMotion.riseReducedMs, easing = OnboardingMotion.easeOut))
        } else {
            delay(OnboardingMotion.riseDelayMs)
            appear.animateTo(1f, tween(OnboardingMotion.riseMs, easing = Emphasized))
        }
    }
    val rise = with(LocalDensity.current) { OnboardingMotion.wordsRise.toPx() }
    val frameShape = RoundedCornerShape(OnboardingLayout.welcomeIcon * OnboardingLayout.iconCorner + OnboardingLayout.welcomeFrame)
    Spacer(Modifier.weight(1f))
    Box(
        Modifier
            .align(Alignment.CenterHorizontally)
            .padding(bottom = OnboardingLayout.welcomeIconBottom)
            .graphicsLayer {
                val shown = appear.value.coerceIn(0f, 1f)
                alpha = shown
                rotationZ = if (reduced) OnboardingMotion.tiltReduced else OnboardingMotion.tiltFrom + OnboardingMotion.tiltTravel * appear.value
                val scale = if (reduced) 1f else OnboardingMotion.scaleFrom + (1f - OnboardingMotion.scaleFrom) * appear.value
                scaleX = scale
                scaleY = scale
            }
            .dropShadow(frameShape, Shadow(radius = 48.dp, color = Color.Black.copy(alpha = 0.18f), offset = DpOffset(0.dp, 12.dp)))
            .background(OnboardingInk.iconFrame, frameShape)
            .padding(OnboardingLayout.welcomeFrame),
    ) {
        AppIconImage(OnboardingLayout.welcomeIcon)
    }
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = OnboardingLayout.wordsInset)
            .graphicsLayer {
                alpha = appear.value.coerceIn(0f, 1f)
                translationY = if (reduced) 0f else (1f - appear.value) * rise
            },
        verticalArrangement = Arrangement.spacedBy(OnboardingLayout.wordsGap),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Heading(AnnotatedString("Meet your new favorite browser"), MaterialType.headlineMedium)
        Text("Get what you want twice as fast.", modifier = Modifier.fillMaxWidth(), style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
    Spacer(Modifier.weight(1f))
    Actions(top = OnboardingLayout.welcomeActionsTop, modifier = Modifier.graphicsLayer { alpha = appear.value.coerceIn(0f, 1f) }) {
        PrimaryAction("Get Started", advance)
    }
}

@Composable
private fun ColumnScope.Blocking(browser: Browser, advance: () -> Unit) {
    val values by browser.store.settingValues.collectAsState()
    fun on(key: SettingKey) = (values[key] as? SettingValue.Bool)?.v1 ?: true
    val rows = listOf(
        "Block Ads" to SettingKey.BLOCKING_ADS,
        "Block Trackers" to SettingKey.BLOCKING_TRACKERS,
        "Block Cookie Banners" to SettingKey.BLOCKING_COOKIE_BANNERS,
    ).map { (title, key) -> ListRow(title, ListToggle(on(key)) { browser.store.setFlag(key, it) }) }
    Page(
        title = accented("Never see another ", "ad", "."),
        subtitle = "Trackers and cookie banners too.",
        hero = ArdiaSymbols.handRaisedFill,
        illustration = { OnboardingList(rows) },
    ) {
        PrimaryAction("Continue", advance)
    }
}

private fun browserRoleManager(context: Context): RoleManager? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) context.getSystemService(RoleManager::class.java) else null

private fun defaultBrowserStatus(context: Context): DefaultBrowserStatus {
    val roles = browserRoleManager(context)
    if (roles != null && roles.isRoleAvailable(RoleManager.ROLE_BROWSER)) {
        val held = roles.isRoleHeld(RoleManager.ROLE_BROWSER)
        return DefaultBrowserStatus(isDefault = held, canAsk = !held)
    }
    val probe = Intent(Intent.ACTION_VIEW, Uri.parse("https://example.com"))
    val handler = context.packageManager.resolveActivity(probe, PackageManager.MATCH_DEFAULT_ONLY)?.activityInfo?.packageName
    return DefaultBrowserStatus(isDefault = handler == context.packageName, canAsk = false)
}

@Composable
private fun ColumnScope.DefaultBrowser(advance: () -> Unit) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    var status by remember { mutableStateOf(defaultBrowserStatus(context)) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { status = defaultBrowserStatus(context) }
    val askRole = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        status = defaultBrowserStatus(context)
        if (status.isDefault) advance()
    }
    val action = when {
        status.isDefault -> null
        status.canAsk -> OnboardingWords.setDefault
        else -> OnboardingWords.openDefaultApps
    }
    val ask: () -> Unit = {
        val roles = browserRoleManager(context)
        if (status.canAsk && roles != null) {
            runCatching { askRole.launch(roles.createRequestRoleIntent(RoleManager.ROLE_BROWSER)) }.onFailure { advance() }
        } else {
            runCatching { context.startActivity(Intent(SystemSettings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS)) }.onFailure { advance() }
        }
    }
    Spacer(Modifier.weight(1f))
    Box(Modifier.fillMaxWidth().padding(horizontal = OnboardingLayout.artInset), contentAlignment = Alignment.Center) {
        LinkBubble()
    }
    Spacer(Modifier.weight(1f))
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(topStart = OnboardingLayout.browserSheetRadius, topEnd = OnboardingLayout.browserSheetRadius))
            .background(scheme.surfaceContainerLow)
            .padding(top = OnboardingLayout.browserSheetTop, bottom = OnboardingLayout.browserSheetBottom),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = OnboardingLayout.actionsInset).padding(top = OnboardingLayout.illustrationInset),
            verticalArrangement = Arrangement.spacedBy(OnboardingLayout.browserColumnGap),
        ) {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(OnboardingLayout.browserWordsGap), horizontalAlignment = Alignment.CenterHorizontally) {
                Heading(
                    AnnotatedString(if (status.isDefault) "Ardia is your default browser" else "Make Ardia your default browser"),
                    TextStyle(fontSize = 28.sp, lineHeight = 34.sp),
                )
                Text(
                    if (status.isDefault) "Links from other apps open in Ardia." else "Open links from other apps in Ardia.",
                    modifier = Modifier.fillMaxWidth(),
                    style = TextStyle(fontSize = 17.sp, lineHeight = 22.sp),
                    color = scheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
            if (action != null) {
                val second = if (status.canAsk) "Select Ardia" else "Choose Browser app"
                OnboardingList(listOf(ListRow("1. Tap “$action”"), ListRow("2. $second")))
            }
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(OnboardingLayout.actionsGap)) {
                if (action != null) {
                    PrimaryAction(action, ask)
                    SecondaryAction("Maybe Later", advance)
                } else {
                    PrimaryAction("Continue", advance)
                }
            }
        }
    }
}

@Composable
private fun LinkBubble() {
    val scheme = MaterialTheme.colorScheme
    val cardShape = RoundedCornerShape(16.dp)
    Row(
        Modifier.clearAndSetSemantics {},
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.Bottom,
    ) {
        Column(
            Modifier
                .width(210.dp)
                .dropShadow(cardShape, Shadow(radius = 16.dp, color = Color.Black.copy(alpha = 0.10f), offset = DpOffset(0.dp, 4.dp)))
                .clip(cardShape)
                .background(scheme.surfaceContainer),
        ) {
            Box(Modifier.fillMaxWidth().height(64.dp).background(Brush.verticalGradient(listOf(OnboardingInk.plumTop, OnboardingInk.plumBottom))))
            Column(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    "The best tapas in Lisbon",
                    style = TextStyle(fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                    color = scheme.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text("timeout.com", style = TextStyle(fontSize = 12.sp, lineHeight = 16.sp), color = scheme.onSurfaceVariant)
            }
        }
        Box(Modifier.padding(bottom = 26.dp)) {
            Symbol(ArdiaSymbols.arrowRight, size = 22.dp, tint = scheme.primary)
        }
        val iconShape = RoundedCornerShape(60.dp * OnboardingLayout.iconCorner)
        Box(
            Modifier
                .padding(bottom = 8.dp)
                .dropShadow(iconShape, Shadow(radius = 12.dp, color = Color.Black.copy(alpha = 0.16f), offset = DpOffset(0.dp, 4.dp))),
        ) {
            AppIconImage(60.dp)
        }
    }
}

@Composable
private fun ColumnScope.SyncStep(sync: AndroidSync?, advance: () -> Unit, connect: () -> Unit) {
    val state = syncStateOf(sync)
    val connected = state?.isEnabled == true
    Page(
        title = accented("Every tab, ", "anywhere", "."),
        subtitle = if (connected) OnboardingWords.syncConnected else OnboardingWords.syncOffer,
        illustration = {
            Box(Modifier.graphicsLayer { scaleX = OnboardingLayout.sketchScale; scaleY = OnboardingLayout.sketchScale }) {
                SyncSketch(connected)
            }
        },
    ) {
        if (connected) {
            PrimaryAction("Continue", advance)
        } else {
            PrimaryAction(OnboardingWords.connect, connect)
            SecondaryAction("Not Now", advance)
        }
    }
}

private object SyncSketchSize {
    val macWidth = 250.dp
    val macHeight = 168.dp
    val macTrailing = 46.dp
    val macBottom = 40.dp
    val macRadius = 12.dp
    val sidebarWidth = 84.dp
    val sidebarPadding = 10.dp
    val sidebarGap = 7.dp
    val light = 7.dp
    val lightGap = 4.dp
    val tabSwatch = 9.dp
    val tabSwatchRadius = 2.5.dp
    val tabGap = 5.dp
    val tabBar = 5.dp
    val qr = 74.dp
    val qrGap = 8.dp
    val lineWide = 90.dp
    val lineNarrow = 64.dp
    val phoneWidth = 92.dp
    val phoneHeight = 186.dp
    val phoneRadius = 22.dp
    val phoneScreenInset = 4.dp
    val notchWidth = 28.dp
    val notchHeight = 8.dp
    val notchTop = 10.dp
    val finder = 58.dp
    const val finderArmShare = 0.28f
    val finderStroke = 3.dp
    val finderQr = 40.dp
    const val finderQrOpacity = 0.85f
    val check = 30.dp
    val phoneBody = Color(0xFF141414)
    val phoneScreen = Color(0xFF383838)
    val trafficLights = listOf(Color(0xFFFF5F57), Color(0xFFFEBC2E), Color(0xFF28C840))
    val tabs = listOf(
        Color(0xFF4691C3) to 44.dp,
        Color(0xFFD37B8B) to 36.dp,
        Color(0xFFD87249) to 48.dp,
        Color(0xFF3EB489) to 30.dp,
        Color(0xFF7873AF) to 40.dp,
    )
}

private val sketchQrRows = listOf(
    "1111111001010101001111111",
    "1000001000100111001000001",
    "1011101010011100101011101",
    "1011101011000011101011101",
    "1011101010101000101011101",
    "1000001010001001101000001",
    "1111111010101010101111111",
    "0000000011001011100000000",
    "1011111001110001001111100",
    "0111010011000110110100010",
    "0010001010011111001101011",
    "1111110110011101100000001",
    "0100111001001011011010111",
    "1010110001100000100101010",
    "1010001101011001011111011",
    "1001000111110010101110001",
    "1000101001110000111110100",
    "0000000011001111100011000",
    "1111111000100110101010111",
    "1000001010001101100011011",
    "1011101010001011111110101",
    "1011101010100000011011111",
    "1011101011111001000001101",
    "1000001000110011100111001",
    "1111111011010000011111111",
)

@Composable
private fun SyncSketch(connected: Boolean) {
    val scheme = MaterialTheme.colorScheme
    val label = scheme.onSurface
    val macShape = RoundedCornerShape(SyncSketchSize.macRadius)
    Box(Modifier.clearAndSetSemantics {}, contentAlignment = Alignment.BottomEnd) {
        Row(
            Modifier
                .padding(end = SyncSketchSize.macTrailing, bottom = SyncSketchSize.macBottom)
                .size(SyncSketchSize.macWidth, SyncSketchSize.macHeight)
                .dropShadow(macShape, Shadow(radius = 36.dp, color = Color.Black.copy(alpha = 0.18f), offset = DpOffset(0.dp, 8.dp)))
                .clip(macShape)
                .border(1.dp, label.copy(alpha = 0.1f), macShape),
        ) {
            Column(
                Modifier
                    .width(SyncSketchSize.sidebarWidth)
                    .fillMaxHeight()
                    .background(Brush.verticalGradient(listOf(scheme.primaryContainer, scheme.surfaceContainerHigh)))
                    .padding(SyncSketchSize.sidebarPadding),
                verticalArrangement = Arrangement.spacedBy(SyncSketchSize.sidebarGap),
            ) {
                Row(Modifier.padding(bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(SyncSketchSize.lightGap)) {
                    SyncSketchSize.trafficLights.forEach { Box(Modifier.size(SyncSketchSize.light).background(it, CircleShape)) }
                }
                SyncSketchSize.tabs.forEach { (swatch, width) ->
                    Row(horizontalArrangement = Arrangement.spacedBy(SyncSketchSize.tabGap), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(SyncSketchSize.tabSwatch).background(swatch, RoundedCornerShape(SyncSketchSize.tabSwatchRadius)))
                        Box(Modifier.size(width, SyncSketchSize.tabBar).background(label.copy(alpha = 0.18f), CircleShape))
                    }
                }
            }
            Column(
                Modifier.weight(1f).fillMaxHeight().background(scheme.surface),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(SyncSketchSize.qrGap, Alignment.CenterVertically),
            ) {
                SketchQr(SyncSketchSize.qr, label)
                Box(Modifier.size(SyncSketchSize.lineWide, SyncSketchSize.tabBar).background(label.copy(alpha = 0.14f), CircleShape))
                Box(Modifier.size(SyncSketchSize.lineNarrow, SyncSketchSize.tabBar).background(label.copy(alpha = 0.1f), CircleShape))
            }
        }
        PhoneSketch(connected)
    }
}

@Composable
private fun PhoneSketch(connected: Boolean) {
    val phoneShape = RoundedCornerShape(SyncSketchSize.phoneRadius)
    val screenShape = RoundedCornerShape(SyncSketchSize.phoneRadius - SyncSketchSize.phoneScreenInset)
    val reduced = rememberReducedMotion()
    Box(
        Modifier
            .size(SyncSketchSize.phoneWidth, SyncSketchSize.phoneHeight)
            .dropShadow(phoneShape, Shadow(radius = 28.dp, color = Color.Black.copy(alpha = 0.25f), offset = DpOffset(0.dp, 8.dp)))
            .background(SyncSketchSize.phoneBody, phoneShape),
        contentAlignment = Alignment.Center,
    ) {
        val screen = Modifier
            .fillMaxSize()
            .padding(SyncSketchSize.phoneScreenInset)
            .clip(screenShape)
        Box(if (connected) screen.background(Brush.verticalGradient(listOf(OnboardingInk.plumTop, OnboardingInk.plumBottom))) else screen.background(SyncSketchSize.phoneScreen))
        AnimatedContent(
            targetState = connected,
            transitionSpec = {
                if (reduced) {
                    fadeIn(tween(OnboardingMotion.reducedStepMs)) togetherWith fadeOut(tween(OnboardingMotion.reducedStepMs))
                } else {
                    val settle = spring<Float>(dampingRatio = 0.9f, stiffness = 224f)
                    (scaleIn(settle, initialScale = 0f) + fadeIn(settle)) togetherWith (scaleOut(settle, targetScale = 0f) + fadeOut(settle))
                }
            },
            contentAlignment = Alignment.Center,
            label = "syncSketchPhone",
        ) { shown ->
            if (shown) {
                Symbol(ArdiaSymbols.checkmark, size = SyncSketchSize.check, tint = Color.White)
            } else {
                Box(Modifier.size(SyncSketchSize.finder), contentAlignment = Alignment.Center) {
                    FinderCorners()
                    Box(Modifier.graphicsLayer { alpha = SyncSketchSize.finderQrOpacity }) {
                        SketchQr(SyncSketchSize.finderQr, Color.White)
                    }
                }
            }
        }
        Box(
            Modifier
                .align(Alignment.TopCenter)
                .offset(y = SyncSketchSize.notchTop)
                .size(SyncSketchSize.notchWidth, SyncSketchSize.notchHeight)
                .background(Color.Black, CircleShape),
        )
    }
}

@Composable
private fun FinderCorners() {
    Canvas(Modifier.size(SyncSketchSize.finder)) {
        val side = size.width
        val arm = side * SyncSketchSize.finderArmShare
        val stroke = SyncSketchSize.finderStroke.toPx()
        val path = Path()
        listOf(
            floatArrayOf(0f, 0f, 1f, 1f),
            floatArrayOf(side, 0f, -1f, 1f),
            floatArrayOf(0f, side, 1f, -1f),
            floatArrayOf(side, side, -1f, -1f),
        ).forEach { (x, y, dx, dy) ->
            path.moveTo(x, y + dy * arm)
            path.lineTo(x, y)
            path.lineTo(x + dx * arm, y)
        }
        drawPath(path, Color.White, style = Stroke(width = stroke, cap = StrokeCap.Round))
    }
}

@Composable
private fun SketchQr(side: Dp, color: Color) {
    Canvas(Modifier.size(side)) {
        val cell = size.width / sketchQrRows.size
        sketchQrRows.forEachIndexed { y, row ->
            row.forEachIndexed { x, bit ->
                if (bit == '1') drawRect(color, topLeft = Offset(x * cell, y * cell), size = Size(cell + 0.5f, cell + 0.5f))
            }
        }
    }
}

@Composable
private fun ConnectSheet(sync: AndroidSync, visible: Boolean, reduced: Boolean, close: () -> Unit) {
    val state = syncStateOf(sync)
    val connected = state?.isEnabled == true
    LaunchedEffect(connected, visible) { if (visible && connected) close() }
    BackHandler(enabled = visible) { close() }
    val rise = spring<IntOffset>(dampingRatio = 1f, stiffness = OnboardingMotion.sheetStiffness)
    val fade = spring<Float>(dampingRatio = 1f, stiffness = OnboardingMotion.sheetStiffness)
    AnimatedVisibility(
        visible = visible,
        enter = if (reduced) fadeIn(tween(OnboardingMotion.reducedSheetInMs)) else slideInVertically(rise) { it } + fadeIn(fade),
        exit = if (reduced) fadeOut(tween(OnboardingMotion.reducedSheetOutMs)) else slideOutVertically(rise) { it } + fadeOut(fade),
    ) {
        val scheme = MaterialTheme.colorScheme
        Box(
            Modifier
                .fillMaxSize()
                .background(OnboardingInk.scrim)
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = close),
        ) {
            Column(
                Modifier
                    .fillMaxSize()
                    .windowInsetsPadding(WindowInsets.systemBars)
                    .padding(top = 10.dp)
                    .clip(RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp))
                    .background(scheme.surfaceContainer)
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {},
            ) {
                Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    BarIconButton(ArdiaSymbols.xmark, "Close", close, tint = scheme.onSurface)
                }
                Text(
                    OnboardingWords.connect,
                    modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 16.dp).semantics { heading() },
                    style = MaterialType.headlineMedium,
                    color = scheme.onSurface,
                )
                Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
                    SyncSettingsPage(sync)
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.AllSet(browser: Browser, finish: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val values by browser.store.settingValues.collectAsState()
    val interval = (values[SettingKey.AUTO_ARCHIVE_INTERVAL] as? SettingValue.Text)?.v1 ?: "day"
    val sharing = (values[SettingKey.TELEMETRY_SHARING] as? SettingValue.Text)?.v1 == "on"
    val tips = listOf("Tap + to search.", "Flick a tab up to close it.", "Swipe a page to go back.", archiveTip(interval))
    Page(
        title = AnnotatedString("You’re all set!"),
        subtitle = "Happy browsing.",
        illustration = { OnboardingList(tips.map { ListRow(it) }) },
    ) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(OnboardingLayout.actionsGap)) {
            OnboardingList(listOf(ListRow(OnboardingWords.sharingToggle, ListToggle(sharing) { browser.store.setText(SettingKey.TELEMETRY_SHARING, if (it) "on" else "off") })))
            Text(
                OnboardingWords.sharingNote,
                modifier = Modifier.fillMaxWidth(),
                style = TextStyle(fontSize = 13.sp, lineHeight = 18.sp),
                color = scheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
        PrimaryAction("Start Browsing", finish)
    }
}

private fun archiveTip(interval: String): String {
    val title = when (interval) {
        "oneHour" -> "after 1 hour"
        "fourHours" -> "after 4 hours"
        "twelveHours" -> "after 12 hours"
        "day" -> "after 1 day"
        "threeDays" -> "after 3 days"
        "week" -> "after 7 days"
        else -> null
    }
    return if (title == null) "Old tabs stay open until you close them." else "Old tabs archive $title."
}
