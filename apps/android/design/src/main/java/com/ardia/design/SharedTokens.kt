package com.ardia.design

import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

object Spacing {
    val none = 0.dp
    val micro = 2.dp
    val hairline = 4.dp
    val tight = 8.dp
    val small = 12.dp
    val page = 16.dp
    val medium = 20.dp
    val large = 24.dp
    val section = 32.dp
    val scale: List<Dp> = listOf(none, micro, hairline, tight, small, page, medium, large, section)
}

internal object SharedColors {
    val formAccent = adaptive(ardiaColor(0x007AFF), ardiaColor(0x0A84FF))
    val destructive = adaptive(ardiaColor(0xFF3B30), ardiaColor(0xFF453A))
}
