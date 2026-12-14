package com.ardia.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import com.ardia.android.ArdiaRustApp
import com.ardia.android.Launch
import com.ardia.android.browse.ElementZapController
import com.ardia.android.theme.ArdiaRustTheme
import com.ardia.android.theme.appearanceOf
import com.ardia.android.browse.ZapState
import com.ardia.design.ArdiaSymbols
import com.ardia.design.ArdiaType
import com.ardia.design.Corners
import com.ardia.design.Motion
import com.ardia.design.Spacing

object ElementZapWords {
    const val TITLE = "Hide Distracting Items"
    const val PROMPT = "Tap something on the page to hide it"
    const val WIDER = "Wider"
    const val NARROWER = "Narrower"
    const val HIDE = "Hide"
    const val UNDO = "Undo"
    const val DONE = "Done"

    fun matches(count: Int): String = when (count) {
        0 -> "Nothing matches"
        1 -> "1 item selected"
        else -> "$count items selected"
    }

    fun hidden(count: Int): String = if (count == 1) "1 item hidden" else "$count items hidden"
}

@Composable
fun ElementZapLayer(app: ArdiaRustApp) {
    val launch by app.launch.collectAsState()
    val browser = (launch as? Launch.Ready)?.browser ?: return
    val controller = remember(browser) { ElementZapController.of(browser) }
    val state by controller.state.collectAsState()
    if (state == null) return
    val values by browser.store.settingValues.collectAsState()
    val selected by browser.selectedTab.collectAsState()
    ArdiaRustTheme(remember(values) { appearanceOf(values) }, incognito = selected?.isPrivate == true) {
        ElementZapOverlay(controller)
    }
}

@Composable
fun ElementZapOverlay(controller: ElementZapController) {
    val state by controller.state.collectAsState()
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(
            visible = state != null,
            enter = fadeIn(Motion.snappy.spec()) + slideInVertically(Motion.snappy.spec()) { it / 2 },
            exit = fadeOut() + slideOutVertically { it / 2 },
        ) {
            state?.let { ElementZapBar(it, controller) }
        }
    }
}

@Composable
fun ElementZapBar(state: ZapState, controller: ElementZapController) {
    val scheme = MaterialTheme.colorScheme
    BackHandler(onBack = controller::done)
    Column(
        Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = Spacing.small, vertical = Spacing.tight)
            .shadow(Spacing.tight, Corners.panel)
            .clip(Corners.panel)
            .background(scheme.surfaceContainerHigh)
            .padding(Spacing.small),
        verticalArrangement = Arrangement.spacedBy(Spacing.tight),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
            Symbol(ArdiaSymbols.eraserFill, tint = scheme.primary)
            Column(Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }) {
                Text(ElementZapWords.TITLE, style = ArdiaType.headline, color = scheme.onSurface)
                Text(
                    zapCaption(state),
                    style = ArdiaType.footnote,
                    color = scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            TextButton(onClick = controller::done) { Text(ElementZapWords.DONE, style = ArdiaType.headline) }
        }
        state.selector?.let { selector ->
            Text(
                selector,
                modifier = Modifier.fillMaxWidth().clip(Corners.tile).background(scheme.surfaceContainerHighest).padding(horizontal = Spacing.small, vertical = Spacing.hairline),
                style = ArdiaType.caption.copy(fontFamily = FontFamily.Monospace),
                color = scheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
            ZapButton(ElementZapWords.UNDO, state.canUndo, Modifier.weight(1f), controller::undo)
            ZapButton(ElementZapWords.NARROWER, state.canNarrower, Modifier.weight(1f), controller::narrower)
            ZapButton(ElementZapWords.WIDER, state.canWider, Modifier.weight(1f), controller::wider)
            ZapButton(ElementZapWords.HIDE, state.selector != null && state.matches > 0, Modifier.weight(1f), controller::hide, primary = true)
        }
    }
}

internal fun zapCaption(state: ZapState): String = when {
    state.selector != null -> ElementZapWords.matches(state.matches)
    state.hiddenThisSession > 0 -> ElementZapWords.hidden(state.hiddenThisSession)
    else -> ElementZapWords.PROMPT
}

@Composable
private fun ZapButton(label: String, enabled: Boolean, modifier: Modifier, onClick: () -> Unit, primary: Boolean = false) {
    val scheme = MaterialTheme.colorScheme
    FilledTonalButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.heightIn(min = Bar.field),
        shape = Corners.field,
        contentPadding = PaddingValues(horizontal = Spacing.hairline),
        colors = if (primary) {
            ButtonDefaults.filledTonalButtonColors(containerColor = scheme.primary, contentColor = scheme.onPrimary)
        } else {
            ButtonDefaults.filledTonalButtonColors()
        },
    ) {
        Text(label, style = ArdiaType.footnote, maxLines = 1)
    }
}
