package com.ardia.android.ui

import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Matrix
import android.graphics.Shader
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntSize
import com.ardia.design.DeckBackdropStyle
import com.ardia.design.DeckMesh
import com.ardia.design.LookRgb
import com.ardia.design.ProfileLook
import com.ardia.design.TabsBackdropMotion
import com.ardia.design.filmGrain
import com.ardia.mobile.StoredTheme
import com.ardia.mobile.themeTextureTile
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.sin

private const val TILE_SIDE = 128
private const val TILE_POINTS_PER_TEXEL = 0.5f
private const val BASE_REACH = 0.75f

private object TextureTiles {
    private val bitmaps = HashMap<String, Bitmap?>()

    fun bitmap(name: String): Bitmap? = synchronized(bitmaps) {
        bitmaps.getOrPut(name) {
            themeTextureTile(name)?.takeIf { it.size == TILE_SIDE * TILE_SIDE }?.let { alpha ->
                Bitmap.createBitmap(IntArray(alpha.size) { (alpha[it].toInt() and 0xFF) shl 24 }, TILE_SIDE, TILE_SIDE, Bitmap.Config.ARGB_8888)
            }
        }
    }
}

private fun color(hex: String?): Color? = hex?.let { LookRgb.parse(it)?.color }

private fun axis(size: Size, degrees: Double, reach: Float, overlay: Boolean): Pair<Offset, Offset> {
    val width = max(size.width, 1f)
    val height = max(size.height, 1f)
    val radians = Math.toRadians(degrees)
    val dx = sin(radians).toFloat()
    val dy = -cos(radians).toFloat()
    val half = if (overlay) (width * abs(dx) + height * abs(dy)) / 2f else hypot(width * dx, height * dy) * hypot(width, height) / (2f * max(width, height))
    val start = Offset(width / 2f - half * dx, height / 2f - half * dy)
    val span = 2f * half * reach
    return start to Offset(start.x + span * dx, start.y + span * dy)
}

private fun DrawScope.drawTexture(name: String?, alpha: Float) {
    val tile = name?.let(TextureTiles::bitmap) ?: return
    if (alpha <= 0f) return
    val shader = BitmapShader(tile, Shader.TileMode.REPEAT, Shader.TileMode.REPEAT).apply {
        setLocalMatrix(Matrix().apply { setScale(density * TILE_POINTS_PER_TEXEL, density * TILE_POINTS_PER_TEXEL) })
    }
    drawRect(ShaderBrush(shader), alpha = alpha)
}

@Composable
fun ThemeDrawingBackdrop(theme: StoredTheme, modifier: Modifier = Modifier) {
    val drawing = theme.drawing
    val fill = color(theme.backdrop.firstOrNull()) ?: color(drawing.under) ?: Color.Gray
    val under = color(drawing.under) ?: fill
    val ramp = drawing.ramp.mapNotNull(::color).let { if (it.size == 1) it + it else it }
    val overlay = color(drawing.overlay)
    Box(
        modifier.clearAndSetSemantics {}.drawWithCache {
            val base = axis(size, drawing.angle, BASE_REACH, overlay = false)
            val cross = axis(size, drawing.angle + 45, 1f, overlay = true)
            val rampBrush = if (ramp.size >= 2) Brush.linearGradient(ramp, base.first, base.second) else null
            val overlayBrush = overlay?.let { Brush.linearGradient(listOf(it.copy(alpha = 0f), it.copy(alpha = drawing.overlayAlpha.toFloat())), cross.first, cross.second) }
            val layer = drawing.layerAlpha.toFloat()
            val layerPaint = if (layer > 0f) Paint().apply { alpha = layer } else null
            val grainAlpha = drawing.grainAlpha.toFloat()
            val textureBrush = if (grainAlpha > 0f) {
                drawing.texture?.let(TextureTiles::bitmap)?.let { tile ->
                    val shader = BitmapShader(tile, Shader.TileMode.REPEAT, Shader.TileMode.REPEAT).apply {
                        setLocalMatrix(Matrix().apply { setScale(density * TILE_POINTS_PER_TEXEL, density * TILE_POINTS_PER_TEXEL) })
                    }
                    ShaderBrush(shader)
                }
            } else null
            onDrawBehind {
                drawRect(fill)
                drawRect(under)
                if (layerPaint != null) {
                    drawContext.canvas.saveLayer(Rect(Offset.Zero, size), layerPaint)
                    rampBrush?.let { drawRect(it) }
                    overlayBrush?.let { drawRect(it) }
                    drawContext.canvas.restore()
                }
                if (textureBrush != null) drawRect(textureBrush, alpha = grainAlpha)
            }
        },
    )
}

@Composable
fun ClassicDeckBackdrop(look: ProfileLook, dark: Boolean, theme: StoredTheme?, modifier: Modifier = Modifier) {
    if (theme != null) {
        ThemeDrawingBackdrop(theme, modifier)
        return
    }
    val mesh = remember(look, dark) { Bitmap.createBitmap(DeckMesh.pixels(look, dark), DeckMesh.WIDTH, DeckMesh.HEIGHT, Bitmap.Config.ARGB_8888).asImageBitmap() }
    val blobs = remember(look, dark) { look.deckBlobs(dark) }
    Box(
        modifier.clearAndSetSemantics {}.drawWithCache {
            val side = max(size.width, size.height) * DeckBackdropStyle.BLOB_SIDE_SHARE
            val radius = max(1f, side / 2f)
            val opacity = DeckBackdropStyle.blobOpacity(dark)
            val placed = blobs.mapIndexed { index, blob ->
                val centre = Offset(
                    size.width * TabsBackdropMotion.placements[index * 2] + (0.5f - TabsBackdropMotion.anchors[index * 2]) * side,
                    size.height * TabsBackdropMotion.placements[index * 2 + 1] + (0.5f - TabsBackdropMotion.anchors[index * 2 + 1]) * side,
                )
                Brush.radialGradient(listOf(blob, blob.copy(alpha = 0f)), centre, radius) to centre
            }
            onDrawBehind {
                drawImage(mesh, dstSize = IntSize(size.width.toInt() + 1, size.height.toInt() + 1), filterQuality = FilterQuality.Low)
                placed.forEach { (brush, centre) -> drawCircle(brush, radius, centre, alpha = opacity) }
            }
        }.filmGrain(DeckBackdropStyle.grainOpacity(dark)),
    )
}
