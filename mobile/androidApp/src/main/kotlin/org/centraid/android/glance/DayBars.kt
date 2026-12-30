package org.centraid.android.glance

import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.res.ResourcesCompat
import org.centraid.android.R
import kotlin.math.max
import kotlin.math.min

/** One bar: [value] runs from 0 to 1, and is null for a day without data. */
internal data class DayBar(val value: Float?, val label: String = "", val now: Boolean = false)

/**
 * Draws any number of bars, at most one of them bright, with an optional dashed line for the average.
 * Answers where the middle of each bar is, for its label.
 */
internal fun Canvas.dayBars(
    area: RectF, bars: List<DayBar>, paint: WidgetPaint, unit: Float = 1f, width: Float = 17f, average: Float? = null,
): List<Float> {
    if (bars.isEmpty()) return emptyList()
    val ink = Paint(Paint.ANTI_ALIAS_FLAG)
    val wide = min(width * unit, max(2 * unit, area.width() / bars.size - 2 * unit))
    val step = if (bars.size > 1) (area.width() - wide) / (bars.size - 1) else 0f
    val middles = bars.mapIndexed { index, bar ->
        val tall = bar.value?.let { max(6 * unit, area.height() * it.coerceIn(0f, 1f)) } ?: (3 * unit)
        val left = area.left + step * index
        val round = minOf(wide / 2, 8 * unit, tall / 2)
        ink.color = if (bar.now) paint.accent else paint.bar
        if (bar.value == null) ink.alpha = 128
        drawRoundRect(left, area.bottom - tall, left + wide, area.bottom, round, round, ink)
        left + wide / 2
    }
    average?.let {
        val y = area.bottom - area.height() * it.coerceIn(0f, 1f)
        ink.color = paint.text
        ink.style = Paint.Style.STROKE
        ink.strokeWidth = 1.5f * unit
        ink.pathEffect = DashPathEffect(floatArrayOf(4 * unit, 4 * unit), 0f)
        drawPath(Path().apply { moveTo(area.left, y); lineTo(area.right, y) }, ink)
    }
    return middles
}

/** The same bars inside Centraid, on a ground of the design tokens. The answer beside them says what they show. */
@Composable
internal fun DayBars(
    bars: List<DayBar>, ground: String, height: Dp, modifier: Modifier = Modifier, width: Dp = 17.dp, average: Float? = null,
) {
    val context = LocalContext.current
    val paint = widgetPaint(context, ground)
    androidx.compose.foundation.Canvas(modifier.fillMaxWidth().height(height).clearAndSetSemantics {}) {
        drawIntoCanvas { canvas ->
            val labels = if (bars.any { it.label.isNotEmpty() }) 18.dp.toPx() else 0f
            val area = RectF(0f, 0f, size.width, size.height - labels)
            val target = canvas.nativeCanvas
            val mirrored = layoutDirection == LayoutDirection.Rtl
            target.save()
            if (mirrored) target.scale(-1f, 1f, size.width / 2, 0f)
            val middles = target.dayBars(area, bars, paint, 1.dp.toPx(), width.value, average)
            target.restore()
            val words = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                textAlign = Paint.Align.CENTER
                textSize = 12.sp.toPx()
            }
            bars.forEachIndexed { index, bar ->
                words.typeface = ResourcesCompat.getFont(
                    context, if (bar.now) R.font.instrument_sans_semibold else R.font.instrument_sans_book,
                )
                words.color = if (bar.now) paint.text else paint.soft
                val x = if (mirrored) size.width - middles[index] else middles[index]
                val half = min(words.measureText(bar.label), size.width) / 2
                target.drawText(bar.label, x.coerceIn(half, size.width - half), size.height - 3.dp.toPx(), words)
            }
        }
    }
}
