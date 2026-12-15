package com.ardia.design

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp

enum class ArdiaButtonKind { Primary, Secondary }

object ArdiaButtonLayout {
    val spinner = 18.dp
    val spinnerStroke = 2.dp
    val icon = 24.dp
}

@Composable
private fun Modifier.busy(loading: Boolean): Modifier {
    if (!loading) return this
    val words = stringResource(R.string.ardia_busy)
    return semantics {
        stateDescription = words
        progressBarRangeInfo = ProgressBarRangeInfo.Indeterminate
    }
}

@Composable
private fun BusyContent(loading: Boolean, content: @Composable () -> Unit) {
    Box(contentAlignment = Alignment.Center) {
        Box(Modifier.alpha(if (loading) 0f else 1f)) { content() }
        if (loading) {
            CircularProgressIndicator(
                Modifier.size(ArdiaButtonLayout.spinner),
                color = LocalContentColor.current,
                strokeWidth = ArdiaButtonLayout.spinnerStroke,
            )
        }
    }
}

@Composable
fun ArdiaButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    kind: ArdiaButtonKind = ArdiaButtonKind.Primary,
    enabled: Boolean = true,
    loading: Boolean = false,
) {
    ArdiaButton(onClick, modifier, kind, enabled, loading) { Text(text) }
}

@Composable
fun ArdiaButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    kind: ArdiaButtonKind = ArdiaButtonKind.Primary,
    enabled: Boolean = true,
    loading: Boolean = false,
    content: @Composable RowScope.() -> Unit,
) {
    val guarded = { if (!loading) onClick() }
    val busyModifier = modifier.busy(loading)
    val body: @Composable RowScope.() -> Unit = { BusyContent(loading) { Row(verticalAlignment = Alignment.CenterVertically) { content() } } }
    when (kind) {
        ArdiaButtonKind.Primary -> Button(onClick = guarded, modifier = busyModifier, enabled = enabled, content = body)
        ArdiaButtonKind.Secondary -> FilledTonalButton(onClick = guarded, modifier = busyModifier, enabled = enabled, content = body)
    }
}

@Composable
fun ArdiaIconButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    filled: Boolean = false,
    enabled: Boolean = true,
    loading: Boolean = false,
) {
    val guarded = { if (!loading) onClick() }
    val busyModifier = modifier.semantics { this.contentDescription = contentDescription }.busy(loading)
    val body: @Composable () -> Unit = {
        BusyContent(loading) { Icon(icon, contentDescription = null, modifier = Modifier.size(ArdiaButtonLayout.icon)) }
    }
    if (filled) {
        FilledTonalIconButton(onClick = guarded, modifier = busyModifier, enabled = enabled, content = body)
    } else {
        IconButton(onClick = guarded, modifier = busyModifier, enabled = enabled, content = body)
    }
}
