package com.ardia.design

import androidx.compose.foundation.shape.CornerBasedShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.ZeroCornerSize
import androidx.compose.ui.unit.Dp

object Corners {
    val control = RoundedCornerShape(Radius.control)
    val tile = RoundedCornerShape(Radius.tile)
    val field = RoundedCornerShape(Radius.field)
    val card = RoundedCornerShape(Radius.card)
    val panel = RoundedCornerShape(Radius.panel)
    val sheet = RoundedCornerShape(Radius.sheet)
    val pill = RoundedCornerShape(percent = 50)

    val tiers: List<Pair<String, RoundedCornerShape>> = Radius.tiers.map { (name, radius) -> name to RoundedCornerShape(radius) }

    fun of(radius: Dp): RoundedCornerShape = RoundedCornerShape(radius)

    fun of(topStart: Dp, topEnd: Dp, bottomEnd: Dp, bottomStart: Dp): RoundedCornerShape =
        RoundedCornerShape(topStart = topStart, topEnd = topEnd, bottomEnd = bottomEnd, bottomStart = bottomStart)

    fun top(radius: Dp): RoundedCornerShape = RoundedCornerShape(topStart = radius, topEnd = radius)

    fun segment(top: Dp, bottom: Dp): RoundedCornerShape = RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)

    fun leading(start: Dp, end: Dp): RoundedCornerShape = RoundedCornerShape(topStart = start, bottomStart = start, topEnd = end, bottomEnd = end)

    fun topOf(shape: CornerBasedShape): CornerBasedShape = shape.copy(bottomStart = ZeroCornerSize, bottomEnd = ZeroCornerSize)
}
