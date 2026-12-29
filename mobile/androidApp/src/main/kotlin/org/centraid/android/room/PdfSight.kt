package org.centraid.android.room

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size

/** Turns the page's own units into places on screen and back. */
internal data class PdfPlace(val origin: Offset, val scale: Float) {
    fun screen(point: Offset): Offset = origin + point * scale
    fun screen(rect: Rect): Rect = Rect(screen(rect.topLeft), rect.size * scale)
    fun page(point: Offset): Offset = (point - origin) / scale
}

/** The room a page is shown in: its size, and [dp] pixels to one unit of the layout. */
internal data class PdfView(val size: Size, val dp: Float) {
    val side: Float get() = 20f * dp
    val top: Float get() = 12f * dp
}

/** How the page is held in the view: as wide as the view at first, up to four times that, and never lost past an edge. */
internal data class PdfSight(val zoom: Float = 1f, val origin: Offset = Offset.Zero) {
    fun place(page: Size, view: PdfView): PdfPlace {
        val scale = fit(page, view) * zoom
        val shown = page * scale
        val x = if (shown.width <= view.size.width - view.side * 2 + 1f) {
            (view.size.width - shown.width) / 2f
        } else {
            origin.x.coerceIn(view.size.width - view.side - shown.width, view.side)
        }
        val y = if (shown.height <= view.size.height - view.top * 2 + 1f) {
            view.top
        } else {
            origin.y.coerceIn(view.size.height - view.top - shown.height, view.top)
        }
        return PdfPlace(Offset(x, y), scale)
    }

    fun moved(step: Offset, page: Size, view: PdfView): PdfSight =
        copy(origin = place(page, view).origin + step).settled(page, view)

    /** The place under [from] goes to [to], [by] times as large. */
    fun pinched(from: Offset, to: Offset, by: Float, page: Size, view: PdfView): PdfSight {
        val held = place(page, view).page(from)
        val zoom = (zoom * by).coerceIn(1f, NEAREST)
        return PdfSight(zoom, to - held * (fit(page, view) * zoom)).settled(page, view)
    }

    /** [box] brought into view, with its words [size] tall large enough to read as they are typed. */
    fun showing(box: Rect, size: Float?, page: Size, view: PdfView): PdfSight {
        val fit = fit(page, view)
        val near = if (size != null && size > 0f) {
            val readable = 16f * view.dp / (size * fit)
            val whole = (view.size.width - 32f * view.dp) / maxOf(box.width * fit, 1f)
            minOf(readable, maxOf(whole, 1f)).coerceIn(1f, NEAREST)
        } else {
            zoom
        }
        val scale = fit * near
        val clear = Rect(Offset.Zero, view.size).let {
            Rect(it.left + 12f * view.dp, it.top + 24f * view.dp, it.right - 12f * view.dp, it.bottom - 24f * view.dp)
        }
        val shown = place(page, view).screen(box)
        if (size == null && clear.contains(shown.topLeft) && clear.contains(shown.bottomRight)) return this
        val x = if (box.width * scale > clear.width) 16f * view.dp else view.size.width / 2f - box.width * scale / 2f
        return PdfSight(near, Offset(x - box.left * scale, view.size.height * 0.4f - box.center.y * scale)).settled(page, view)
    }

    private fun settled(page: Size, view: PdfView) = copy(origin = place(page, view).origin)

    companion object {
        const val NEAREST = 4f

        fun fit(page: Size, view: PdfView): Float = (view.size.width - view.side * 2).coerceAtLeast(1f) / page.width.coerceAtLeast(1f)

        fun between(from: PdfSight, to: PdfSight, part: Float) = PdfSight(
            from.zoom + (to.zoom - from.zoom) * part,
            from.origin + (to.origin - from.origin) * part,
        )
    }
}
