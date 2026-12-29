package org.centraid.android.room

import android.graphics.Paint
import android.graphics.Typeface
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomPdfField
import centraid.core.v1.RoomPdfFieldKind
import centraid.core.v1.RoomPdfInk
import centraid.core.v1.RoomPdfMark
import centraid.core.v1.RoomPdfPage
import centraid.core.v1.RoomPdfRect
import org.centraid.android.kit.PdfWords
import kotlin.math.roundToInt

internal fun RoomPdfRect?.frame(): Rect =
    if (this == null) Rect.Zero else Rect(x.toFloat(), y.toFloat(), (x + w).toFloat(), (y + h).toFloat())

internal fun Rect.told() = RoomPdfRect(x = left.toDouble(), y = top.toDouble(), w = width.toDouble(), h = height.toDouble())

private val RoomPdfInk?.color: Color get() = paperColor(this?.rgb ?: 0)

/** A mark's box while a finger moves it. */
internal data class PdfHeld(val mover: String, val box: Rect)

internal fun boxOf(mark: RoomPdfMark, held: PdfHeld?): Rect =
    held?.box?.takeIf { held.mover == mark.move_selector_id } ?: mark.box.frame()

private val MATCH = Color(0xFFFBE9B0)
private val CURRENT_MATCH = Color(0xFFF2B01E)
internal const val LEADING = 1.15f

/** The page and everything on it, drawn on white paper on a light and a dark phone alike. */
internal class PdfPagePaper(
    private val page: RoomPdfPage,
    private val image: ImageBitmap?,
    private val place: PdfPlace,
    private val pageSize: Size,
    private val held: PdfHeld?,
    private val found: List<List<Rect>>,
    private val accent: Color,
) {
    fun DrawScope.paper() {
        val sheet = place.screen(Rect(Offset.Zero, pageSize))
        val edge = Path().apply { addRoundRect(RoundRect(sheet, CornerRadius(4.dp.toPx()))) }
        clipPath(edge) {
            drawRect(Color.White, sheet.topLeft, sheet.size)
            image?.let {
                drawImage(
                    it,
                    dstOffset = IntOffset(sheet.left.roundToInt(), sheet.top.roundToInt()),
                    dstSize = IntSize(sheet.width.roundToInt(), sheet.height.roundToInt()),
                    filterQuality = FilterQuality.Medium,
                )
            }
            found.forEachIndexed { index, washes ->
                val color = if (index + 1 == page.find_current) CURRENT_MATCH else MATCH
                washes.forEach { wash ->
                    val shown = place.screen(wash).inflate(1.dp.toPx())
                    drawRoundRect(color, shown.topLeft, shown.size, CornerRadius(2.dp.toPx()), blendMode = BlendMode.Multiply)
                }
            }
            page.marks.forEach { mark(it) }
            page.fields.forEach { field(it) }
        }
        page.marks.filter { it.picked }.forEach { outline(it) }
    }

    private fun DrawScope.mark(mark: RoomPdfMark) {
        val was = mark.box.frame()
        val now = boxOf(mark, held)
        val wide = now.width / was.width.coerceAtLeast(0.01f)
        val tall = now.height / was.height.coerceAtLeast(0.01f)
        val ink = mark.ink
        mark.washes.forEach { wash ->
            val shown = place.screen(wash.frame())
            drawRect(ink.color, shown.topLeft, shown.size, alpha = (ink?.cover_milli ?: 0) / 1000f, blendMode = BlendMode.Multiply)
        }
        val style = pen(((ink?.width ?: 0.0) * tall * place.scale).toFloat())
        mark.strokes.forEach { stroke ->
            val points = stroke.points.map {
                place.screen(Offset(now.left + (it.x.toFloat() - was.left) * wide, now.top + (it.y.toFloat() - was.top) * tall))
            }
            drawPath(line(points), ink.color, style = style)
        }
        val text = mark.text
        if (text != null && text.entry == null) {
            val size = text.size.toFloat() * wide
            write(text.words, size, now.left + 1f, now.top + size, ink.color)
        }
    }

    private fun DrawScope.write(words: String, size: Float, x: Float, baseline: Float, color: Color) {
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color.toArgb()
            textSize = size * place.scale
            typeface = Typeface.SANS_SERIF
        }
        words.split('\n').forEachIndexed { index, line ->
            val at = place.screen(Offset(x, baseline + index * size * LEADING))
            drawContext.canvas.nativeCanvas.drawText(line, at.x, at.y, paint)
        }
    }

    private fun DrawScope.field(field: RoomPdfField) {
        val box = field.box.frame()
        val shown = place.screen(box)
        if (field.changed && field.entry == null) {
            val inside = place.screen(box.deflate(1f))
            drawRect(Color.White, inside.topLeft, inside.size)
            clipRect(shown.left, shown.top, shown.right, shown.bottom) {
                when (field.kind) {
                    RoomPdfFieldKind.ROOM_PDF_FIELD_KIND_TICK, RoomPdfFieldKind.ROOM_PDF_FIELD_KIND_RADIO -> if (field.on) chosen(field.kind, shown)
                    else -> write(field.value_, field.size.toFloat(), box.left + 1f, box.top + field.baseline.toFloat(), Color.Black)
                }
            }
        }
        if (field.current) {
            val around = shown.inflate(1.dp.toPx())
            drawRoundRect(accent, around.topLeft, around.size, CornerRadius(3.dp.toPx()), Stroke(2.dp.toPx()))
        }
    }

    private fun DrawScope.chosen(kind: RoomPdfFieldKind, box: Rect) {
        if (kind == RoomPdfFieldKind.ROOM_PDF_FIELD_KIND_RADIO) {
            drawCircle(Color.Black, minOf(box.width, box.height) * 0.25f, box.center)
            return
        }
        val tick = listOf(Offset(0.22f, 0.54f), Offset(0.42f, 0.74f), Offset(0.78f, 0.28f))
            .map { Offset(box.left + box.width * it.x, box.top + box.height * it.y) }
        drawPath(line(tick), Color.Black, style = pen(box.height * 0.1f))
    }

    private fun DrawScope.outline(mark: RoomPdfMark) {
        val shown = place.screen(boxOf(mark, held)).inflate(1.dp.toPx())
        val dashes = PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(), 3.dp.toPx()))
        drawRect(accent, shown.topLeft, shown.size, style = Stroke(1.5.dp.toPx(), pathEffect = dashes))
        if (mark.move_selector_id.isNotEmpty()) drawCircle(accent, 9.dp.toPx(), shown.bottomRight)
    }
}

internal fun pen(width: Float) = Stroke(width.coerceAtLeast(0.5f), cap = StrokeCap.Round, join = StrokeJoin.Round)

internal fun line(points: List<Offset>) = Path().apply {
    points.firstOrNull()?.let { moveTo(it.x, it.y) }
    points.drop(1).forEach { lineTo(it.x, it.y) }
}

/** What the finger is laying down now. */
internal fun DrawScope.live(ink: RoomPdfInk?, stroke: List<Offset>, wash: PdfWords, place: PdfPlace) {
    if (stroke.isNotEmpty()) {
        drawPath(line(stroke.map(place::screen)), ink.color, style = pen(((ink?.width ?: 0.0) * place.scale).toFloat()))
    }
    wash.washes.forEach {
        val shown = place.screen(Rect(it.left, it.top, it.right, it.bottom))
        drawRect(ink.color, shown.topLeft, shown.size, alpha = (ink?.cover_milli ?: 0) / 1000f, blendMode = BlendMode.Multiply)
    }
}
