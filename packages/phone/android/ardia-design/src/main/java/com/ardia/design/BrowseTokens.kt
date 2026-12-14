package com.ardia.design

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

object BrowsePalette {
    val foregroundPrimary = adaptive(ardiaColor(0x0E0F10, 0.9f), Color.White.copy(alpha = 0.8f))
    val foregroundSecondary = adaptive(Color.Black.copy(alpha = 0.5f), Color.White.copy(alpha = 0.5f))
    val popover = Palette.panel
    val loadingBorder = Palette.accent
    val findError = ardiaColor(0xC93333)
    val fieldFill = adaptive(Color.Black.copy(alpha = 0.06f), Color.White.copy(alpha = 0.12f))
    val searchAccent = Palette.formAccent
    val toolbarTile = adaptive(Color.Black.copy(alpha = 0.05f), Color.White.copy(alpha = 0.08f))
}

object BrowseLayout {
    const val sheetTintShare = 0.8f
    const val trayDim = 0.28f
    val barCenterFromBottom = 44.dp
    val hitTarget = 44.dp
    val barHeight = 75.dp
    val toolbarTile = 78.dp
}
