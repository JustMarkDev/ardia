package com.ardia.design

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathNode
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

internal const val STROKE = 1.9f
internal const val BOLD = 2.1f
internal const val SHIELD = "M12 2.8l7.5 2.9v5.6c0 4.8-3.1 8.6-7.5 10-4.4-1.4-7.5-5.2-7.5-10V5.7z"
internal const val CLOUD = "M7 19C4.2 19 2.5 17.1 2.5 14.8C2.5 12.6 4.1 10.9 6.3 10.7C7 7.6 9.4 5.5 12.4 5.5C15.4 5.5 17.6 7.5 18.2 10.3" +
    "C20.2 10.7 21.5 12.4 21.5 14.6C21.5 17 19.7 19 17.2 19Z"
internal const val DOCUMENT = "M13.5 3H7.5A2.5 2.5 0 0 0 5 5.5v13A2.5 2.5 0 0 0 7.5 21h9a2.5 2.5 0 0 0 2.5-2.5V8.5z"
internal const val DOCUMENT_FOLD = "M13.5 3v3.5a2 2 0 0 0 2 2H19"

internal class SymbolPath {
    val nodes = ArrayList<PathNode>()

    fun svg(data: String) {
        nodes += addPathNodes(data)
    }

    fun moveTo(x: Float, y: Float) {
        nodes += PathNode.MoveTo(x, y)
    }

    fun lineTo(x: Float, y: Float) {
        nodes += PathNode.LineTo(x, y)
    }

    fun close() {
        nodes += PathNode.Close
    }

    fun line(x1: Float, y1: Float, x2: Float, y2: Float) {
        moveTo(x1, y1)
        lineTo(x2, y2)
    }

    fun polyline(vararg points: Float) {
        moveTo(points[0], points[1])
        for (index in 2 until points.size step 2) lineTo(points[index], points[index + 1])
    }

    fun polygon(vararg points: Float) {
        polyline(*points)
        close()
    }

    fun ellipse(centerX: Float, centerY: Float, radiusX: Float, radiusY: Float) {
        moveTo(centerX - radiusX, centerY)
        nodes += PathNode.ArcTo(radiusX, radiusY, 0f, true, true, centerX + radiusX, centerY)
        nodes += PathNode.ArcTo(radiusX, radiusY, 0f, true, true, centerX - radiusX, centerY)
        close()
    }

    fun circle(centerX: Float, centerY: Float, radius: Float) = ellipse(centerX, centerY, radius, radius)

    fun roundRect(x: Float, y: Float, width: Float, height: Float, radius: Float) {
        val r = minOf(radius, width / 2, height / 2)
        moveTo(x + r, y)
        lineTo(x + width - r, y)
        nodes += PathNode.ArcTo(r, r, 0f, false, true, x + width, y + r)
        lineTo(x + width, y + height - r)
        nodes += PathNode.ArcTo(r, r, 0f, false, true, x + width - r, y + height)
        lineTo(x + r, y + height)
        nodes += PathNode.ArcTo(r, r, 0f, false, true, x, y + height - r)
        lineTo(x, y + r)
        nodes += PathNode.ArcTo(r, r, 0f, false, true, x + r, y)
        close()
    }

    fun sparkle(centerX: Float, centerY: Float, radius: Float) {
        val pinch = radius * 0.14f
        moveTo(centerX, centerY - radius)
        nodes += PathNode.QuadTo(centerX + pinch, centerY - pinch, centerX + radius, centerY)
        nodes += PathNode.QuadTo(centerX + pinch, centerY + pinch, centerX, centerY + radius)
        nodes += PathNode.QuadTo(centerX - pinch, centerY + pinch, centerX - radius, centerY)
        nodes += PathNode.QuadTo(centerX - pinch, centerY - pinch, centerX, centerY - radius)
        close()
    }
}

internal class SymbolScope(private val builder: ImageVector.Builder) {
    fun stroke(width: Float = STROKE, block: SymbolPath.() -> Unit) {
        builder.addPath(
            pathData = SymbolPath().apply(block).nodes,
            stroke = SolidColor(Color.Black),
            strokeLineWidth = width,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        )
    }

    fun fill(evenOdd: Boolean = false, block: SymbolPath.() -> Unit) {
        builder.addPath(
            pathData = SymbolPath().apply(block).nodes,
            pathFillType = if (evenOdd) PathFillType.EvenOdd else PathFillType.NonZero,
            fill = SolidColor(Color.Black),
        )
    }

    fun roundedFill(width: Float, block: SymbolPath.() -> Unit) {
        builder.addPath(
            pathData = SymbolPath().apply(block).nodes,
            fill = SolidColor(Color.Black),
            stroke = SolidColor(Color.Black),
            strokeLineWidth = width,
            strokeLineJoin = StrokeJoin.Round,
        )
    }

    fun group(
        rotate: Float = 0f,
        pivotX: Float = 12f,
        pivotY: Float = 12f,
        scale: Float = 1f,
        translationX: Float = 0f,
        translationY: Float = 0f,
        block: SymbolScope.() -> Unit,
    ) {
        builder.addGroup(
            rotate = rotate,
            pivotX = pivotX,
            pivotY = pivotY,
            scaleX = scale,
            scaleY = scale,
            translationX = translationX,
            translationY = translationY,
        )
        block()
        builder.clearGroup()
    }
}

internal fun symbol(name: String, block: SymbolScope.() -> Unit): ImageVector {
    val builder = ImageVector.Builder(name = name, defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 24f, viewportHeight = 24f)
    SymbolScope(builder).block()
    return builder.build()
}

internal fun SymbolScope.raisedHand() {
    fill {
        roundRect(6.9f, 4.6f, 2.6f, 10f, 1.3f)
        roundRect(9.9f, 2.8f, 2.6f, 11f, 1.3f)
        roundRect(12.9f, 3.6f, 2.6f, 10f, 1.3f)
        roundRect(15.9f, 6f, 2.4f, 8.5f, 1.2f)
        roundRect(6.9f, 9.8f, 11.4f, 11.7f, 4.6f)
    }
    group(rotate = -38f, pivotX = 7f, pivotY = 15f) { fill { roundRect(2.4f, 13.8f, 6.6f, 2.5f, 1.25f) } }
}

internal fun SymbolScope.laptop(screenX: Float, screenWidth: Float, baseFrom: Float, baseTo: Float) {
    stroke { roundRect(screenX, 5f, screenWidth, 10.5f, 1.6f) }
    stroke(BOLD) { line(baseFrom, 18.5f, baseTo, 18.5f) }
}
