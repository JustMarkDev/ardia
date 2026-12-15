package com.ardia.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.SearchScopeInfo

object SearchScopeRules {
    fun keywordBeforeSpace(typed: String, next: String): String? {
        if (next.length != typed.length + 1 || !next.startsWith(typed) || !next.endsWith(' ')) return null
        if (typed.isEmpty() || typed.any { it.isWhitespace() }) return null
        return typed
    }

    fun exitsOnBackspace(text: String, scoped: Boolean): Boolean = scoped && text.isEmpty()

    fun placeholder(scope: SearchScopeInfo?): String = scope?.let { "Search ${it.name}" } ?: "Search or type address"

    fun offerLabel(scope: SearchScopeInfo): String = "Search ${scope.name}"
}

fun LayoutCoordinates.rootRect(): Rect = Rect(positionInRoot(), size.toSize())

@Composable
fun SearchScopePill(scope: SearchScopeInfo, onExit: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier = Modifier
            .padding(end = 8.dp)
            .height(32.dp)
            .widthIn(max = 160.dp)
            .clip(CircleShape)
            .background(scheme.secondaryContainer)
            .clickable(onClickLabel = "Leave ${scope.name}", onClick = onExit)
            .padding(start = 12.dp, end = 8.dp)
            .semantics { contentDescription = "Searching ${scope.name}" },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(scope.name, style = MaterialType.labelLarge, color = scheme.onSecondaryContainer, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
        Symbol(ArdiaSymbols.xmark, size = 14.dp, tint = scheme.onSecondaryContainer)
    }
}

@Composable
fun OfferedScopeChip(scope: SearchScopeInfo, onEnter: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier = modifier
            .height(36.dp)
            .clip(CircleShape)
            .background(scheme.surfaceContainerHigh)
            .clickable(onClick = onEnter)
            .padding(horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Symbol(ArdiaSymbols.magnifyingglass, size = 16.dp, tint = scheme.primary)
        Text(SearchScopeRules.offerLabel(scope), style = MaterialType.labelLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}
