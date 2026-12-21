package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenuGroup
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.DropdownMenuPopup
import androidx.compose.material3.MenuDefaults
import androidx.compose.material3.MenuItemShapes
import androidx.compose.material3.SelectableDropdownMenuItem
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.ardia.design.ArdiaSymbols

internal class MenuItems {
    private val groups = mutableListOf<MutableList<@Composable (MenuItemShapes) -> Unit>>()

    fun nextGroup() {
        groups.add(mutableListOf())
    }

    fun menuItem(
        text: @Composable () -> Unit,
        onClick: () -> Unit,
        leadingIcon: @Composable (() -> Unit)? = null,
        enabled: Boolean = true,
        selected: Boolean? = null,
    ) {
        if (groups.isEmpty()) nextGroup()
        groups.last().add { shapes ->
            if (selected == null) {
                DropdownMenuItem(onClick = onClick, text = text, shape = shapes.shape, leadingIcon = leadingIcon, enabled = enabled)
            } else {
                SelectableDropdownMenuItem(
                    selected = selected,
                    onClick = onClick,
                    text = text,
                    shapes = shapes,
                    leadingIcon = leadingIcon,
                    selectedLeadingIcon = { Symbol(ArdiaSymbols.checkmark, size = 18.dp) },
                    enabled = enabled,
                )
            }
        }
    }

    @Composable
    fun Content(containerColor: Color) {
        val visible = groups.filter { it.isNotEmpty() }
        Column(
            modifier = Modifier
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 4.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(MenuDefaults.GroupSpacing + 2.dp),
        ) {
            visible.forEachIndexed { index, items ->
                DropdownMenuGroup(
                    shapes = MenuDefaults.groupShape(index, visible.size),
                    modifier = Modifier.fillMaxWidth(),
                    containerColor = containerColor,
                    contentPadding = PaddingValues(vertical = 4.dp),
                ) {
                    items.forEachIndexed { position, item ->
                        val first = index == 0 && position == 0
                        val last = index == visible.lastIndex && position == items.lastIndex
                        val shape = when {
                            first && last -> MenuDefaults.selectedItemShape
                            first -> MenuDefaults.leadingItemShape
                            last -> MenuDefaults.trailingItemShape
                            else -> MenuDefaults.middleItemShape
                        }
                        item(MenuDefaults.itemShapes(shape = shape))
                    }
                }
            }
        }
    }
}

@Composable
internal fun ExpressiveMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    containerColor: Color = MenuDefaults.groupStandardContainerColor,
    content: MenuItems.() -> Unit,
) {
    DropdownMenuPopup(expanded = expanded, onDismissRequest = onDismissRequest) {
        MenuItems().apply(content).Content(containerColor)
    }
}
