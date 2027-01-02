package org.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Typeface
import centraid.core.v1.RoomPhotoColours
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomPhotoDrawing
import centraid.core.v1.RoomPhotoMark
import centraid.core.v1.ShellRenderEdit
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt

private const val MOST_PIXELS = 24_000_000.0

internal data class PhotoSize(val width: Int, val height: Int)

internal data class PhotoCut(val x: Int, val y: Int, val width: Int, val height: Int)

/** The steps of `RoomPhotoColours` in room.proto, shared by the preview and the saved file. */
internal data class PhotoEditPlan(
    val quarters: Int = 0,
    val straighten: Int = 0,
    val flipped: Boolean = false,
    val cropX: Int = 0,
    val cropY: Int = 0,
    val cropW: Int = 1000,
    val cropH: Int = 1000,
) {
    private val sideways: Boolean get() = quarters % 2 == 1

    fun turned(photo: PhotoSize): PhotoSize = if (sideways) PhotoSize(photo.height, photo.width) else photo

    fun cropped(photo: PhotoSize): PhotoCut {
        val frame = turned(photo)
        fun edge(milli: Int, side: Int): Int = ((milli.toLong() * side + 500) / 1000).toInt()
        val width = edge(cropW, frame.width).coerceIn(1, frame.width)
        val height = edge(cropH, frame.height).coerceIn(1, frame.height)
        val left = min(edge(cropX, frame.width), frame.width - width)
        val top = min(edge(cropY, frame.height), frame.height - height)
        return PhotoCut(left, top, width, height)
    }

    fun saved(photo: PhotoSize, video: Boolean): PhotoSize {
        val kept = cropped(if (video) photo else bounded(photo))
        if (!video) return PhotoSize(kept.width, kept.height)
        return PhotoSize(max(2, kept.width / 2 * 2), max(2, kept.height / 2 * 2))
    }

    /** The upright photo [width] by [height] onto its whole turned frame, both measured down from the top. */
    fun turning(width: Float, height: Float): Matrix = Matrix().apply {
        if (flipped) postConcat(affine(-1f, 0f, width, 0f, 1f, 0f))
        when (quarters % 4) {
            1 -> postConcat(affine(0f, -1f, height, 1f, 0f, 0f))
            2 -> postConcat(affine(-1f, 0f, width, 0f, -1f, height))
            3 -> postConcat(affine(0f, 1f, 0f, -1f, 0f, width))
        }
        if (straighten == 0 || width <= 0 || height <= 0) return@apply
        val across = if (sideways) height else width
        val down = if (sideways) width else height
        val angle = Math.toRadians(abs(straighten).toDouble())
        val grown = (cos(angle) + sin(angle) * max(across / down, down / across)).toFloat()
        postRotate(straighten.toFloat(), across / 2, down / 2)
        postScale(grown, grown, across / 2, down / 2)
    }

    /** The upright photo onto its whole turned frame, lying at [left] and [top] and [width] by [height]. */
    fun onto(photo: PhotoSize, left: Float, top: Float, width: Float, height: Float): Matrix = Matrix().apply {
        val across = if (sideways) height else width
        val down = if (sideways) width else height
        postScale(across / photo.width, down / photo.height)
        postConcat(turning(across, down))
        postTranslate(left, top)
    }

    /** The upright photo onto the finished frame of [finished]. */
    fun placement(photo: PhotoSize, finished: PhotoSize): Matrix {
        val small = bounded(photo)
        val kept = cropped(small)
        return Matrix().apply {
            if (small != photo) postScale(small.width.toFloat() / photo.width, small.height.toFloat() / photo.height)
            postConcat(turning(small.width.toFloat(), small.height.toFloat()))
            postTranslate(-kept.x.toFloat(), -kept.y.toFloat())
            if (finished.width != kept.width || finished.height != kept.height) {
                postScale(finished.width.toFloat() / kept.width, finished.height.toFloat() / kept.height)
            }
        }
    }

    companion object {
        fun bounded(photo: PhotoSize): PhotoSize {
            val count = photo.width.toDouble() * photo.height
            if (count <= MOST_PIXELS) return photo
            val scale = sqrt(MOST_PIXELS / count)
            return PhotoSize(max(1, (photo.width * scale).toInt()), max(1, (photo.height * scale).toInt()))
        }

        fun of(edit: ShellRenderEdit) = PhotoEditPlan(
            edit.quarters % 4, edit.straighten, edit.flip_horizontal,
            edit.crop_x_milli, edit.crop_y_milli, edit.crop_w_milli, edit.crop_h_milli,
        )

        fun of(stage: RoomPhotoCrop, whole: Boolean): PhotoEditPlan {
            val turned = PhotoEditPlan(stage.quarters % 4, stage.straighten, stage.flip_horizontal)
            if (whole) return turned
            return turned.copy(
                cropX = stage.crop_x_milli, cropY = stage.crop_y_milli,
                cropW = stage.crop_w_milli, cropH = stage.crop_h_milli,
            )
        }

        /** The pixels as the file holds them onto the upright photo, for an EXIF orientation of 1 to 8. */
        fun upright(orientation: Int, stored: PhotoSize): Pair<Matrix, PhotoSize> {
            val width = stored.width.toFloat()
            val height = stored.height.toFloat()
            val matrix = when (orientation) {
                2 -> affine(-1f, 0f, width, 0f, 1f, 0f)
                3 -> affine(-1f, 0f, width, 0f, -1f, height)
                4 -> affine(1f, 0f, 0f, 0f, -1f, height)
                5 -> affine(0f, 1f, 0f, 1f, 0f, 0f)
                6 -> affine(0f, -1f, height, 1f, 0f, 0f)
                7 -> affine(0f, -1f, height, -1f, 0f, width)
                8 -> affine(0f, 1f, 0f, -1f, 0f, width)
                else -> Matrix()
            }
            return matrix to if (orientation in 5..8) PhotoSize(stored.height, stored.width) else stored
        }
    }
}

private fun affine(a: Float, b: Float, x: Float, c: Float, d: Float, y: Float): Matrix =
    Matrix().apply { setValues(floatArrayOf(a, b, x, c, d, y, 0f, 0f, 1f)) }

private const val ONE = 4096
private const val COLOUR_ROWS = 64

internal class PhotoColours(private val matrix: IntArray, val curve: IntArray, val unchanged: Boolean) {
    private val parts = Array(9) { at ->
        val by = matrix[at / 3 * 5 + at % 3]
        IntArray(256) { by * curve[it] }
    }
    private val added = IntArray(3) { matrix[it * 5 + 4] + matrix[it * 5 + 3] * 255 + ONE / 2 }

    /** The same numbers for a video's shader: the matrix a column at a time, then what is added. */
    val columns: FloatArray get() = FloatArray(9) { matrix[it % 3 * 5 + it / 3].toFloat() }
    val addedAfter: FloatArray get() = FloatArray(3) { added[it].toFloat() }

    fun colour(pixels: IntArray, count: Int = pixels.size) {
        if (unchanged) return
        val (redOfRed, redOfGreen, redOfBlue) = parts
        val greenOfRed = parts[3]
        val greenOfGreen = parts[4]
        val greenOfBlue = parts[5]
        val blueOfRed = parts[6]
        val blueOfGreen = parts[7]
        val blueOfBlue = parts[8]
        val (red, green, blue) = added
        for (at in 0 until count) {
            val pixel = pixels[at]
            val r = pixel ushr 16 and 0xff
            val g = pixel ushr 8 and 0xff
            val b = pixel and 0xff
            val newRed = level(redOfRed[r] + redOfGreen[g] + redOfBlue[b] + red)
            val newGreen = level(greenOfRed[r] + greenOfGreen[g] + greenOfBlue[b] + green)
            val newBlue = level(blueOfRed[r] + blueOfGreen[g] + blueOfBlue[b] + blue)
            pixels[at] = (0xff shl 24) or (newRed shl 16) or (newGreen shl 8) or newBlue
        }
    }

    private fun level(sum: Int): Int = (sum shr 12).coerceIn(0, 255)

    /** In place, a few rows at a time. */
    fun colour(bitmap: Bitmap, between: () -> Unit = {}) {
        if (unchanged) return
        val row = IntArray(bitmap.width * COLOUR_ROWS)
        for (top in 0 until bitmap.height step COLOUR_ROWS) {
            between()
            val rows = min(COLOUR_ROWS, bitmap.height - top)
            bitmap.getPixels(row, 0, bitmap.width, 0, top, bitmap.width, rows)
            colour(row, bitmap.width * rows)
            bitmap.setPixels(row, 0, bitmap.width, 0, top, bitmap.width, rows)
        }
    }

    companion object {
        val NONE = PhotoColours(
            IntArray(20) { if (it % 6 == 0) ONE else 0 }, IntArray(256) { it }, unchanged = true,
        )

        fun of(sent: RoomPhotoColours?): PhotoColours {
            if (sent == null || sent.matrix.size != 20 || sent.curve.size != 256) return NONE
            return PhotoColours(
                sent.matrix.toIntArray(), IntArray(256) { sent.curve[it].toInt() and 0xff }, sent.unchanged,
            )
        }

        /** How many pixels have each brightness, 0 to 255. */
        fun brightness(bitmap: Bitmap): List<Int> {
            val counts = IntArray(256)
            val row = IntArray(bitmap.width)
            for (top in 0 until bitmap.height) {
                bitmap.getPixels(row, 0, bitmap.width, 0, top, bitmap.width, 1)
                for (pixel in row) {
                    val light = 2126 * (pixel ushr 16 and 0xff) + 7152 * (pixel ushr 8 and 0xff) + 722 * (pixel and 0xff)
                    counts[(light + 5000) / 10_000] += 1
                }
            }
            return counts.asList()
        }
    }
}

internal const val MARK_UNITS = 10_000f
internal const val MARK_LINE_HEIGHT = 1.2f

/** The marks over a frame [width] by [height], by the same strokes in the preview and the saved file. */
internal fun drawMarks(marks: List<RoomPhotoMark>, canvas: Canvas, width: Float, height: Float) {
    for (mark in marks) drawMark(mark, canvas, width, height)
}

internal fun drawMarks(drawing: RoomPhotoDrawing?, canvas: Canvas, width: Float, height: Float) =
    drawMarks(drawing?.marks.orEmpty(), canvas, width, height)

private fun drawMark(mark: RoomPhotoMark, canvas: Canvas, width: Float, height: Float) {
    val across = width / MARK_UNITS
    val down = height / MARK_UNITS
    val longer = max(across, down)
    val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = (0xff shl 24) or mark.rgb
        alpha = (mark.opacity_percent * 255 + 50) / 100
    }
    val stroke = mark.stroke
    val words = mark.words
    if (stroke != null) {
        val points = stroke.points
        if (points.size < 2) return
        val thick = stroke.width * longer
        if (points.size == 2) {
            canvas.drawCircle(points[0] * across, points[1] * down, thick / 2, paint)
            return
        }
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = thick
        paint.strokeCap = Paint.Cap.ROUND
        paint.strokeJoin = Paint.Join.ROUND
        val path = Path()
        path.moveTo(points[0] * across, points[1] * down)
        for (at in 2 until points.size - 1 step 2) path.lineTo(points[at] * across, points[at + 1] * down)
        canvas.drawPath(path, paint)
    } else if (words != null) {
        paint.typeface = Typeface.DEFAULT_BOLD
        paint.textSize = words.size * longer
        paint.textAlign = Paint.Align.CENTER
        val step = paint.textSize * MARK_LINE_HEIGHT
        val lines = words.text.split('\n')
        val face = paint.fontMetrics
        val top = words.y * down - step * lines.size / 2
        val first = top + (step - (face.descent - face.ascent)) / 2 - face.ascent
        lines.forEachIndexed { row, line -> canvas.drawText(line, words.x * across, first + step * row, paint) }
    }
}

/** Half the width and half the height of [mark] over a frame [width] by [height], and its centre. */
internal data class MarkBox(val x: Float, val y: Float, val halfWidth: Float, val halfHeight: Float)

internal fun boxOf(mark: RoomPhotoMark, width: Float, height: Float): MarkBox? {
    val across = width / MARK_UNITS
    val down = height / MARK_UNITS
    val longer = max(across, down)
    mark.words?.let { words ->
        val paint = Paint().apply {
            typeface = Typeface.DEFAULT_BOLD
            textSize = words.size * longer
        }
        val lines = words.text.split('\n')
        val widest = lines.maxOf { paint.measureText(it) }
        return MarkBox(
            words.x * across, words.y * down,
            max(widest, paint.textSize) / 2, paint.textSize * MARK_LINE_HEIGHT * lines.size / 2,
        )
    }
    val points = mark.stroke?.points ?: return null
    if (points.size < 2) return null
    val xs = points.indices.filter { it % 2 == 0 }.map { points[it] * across }
    val ys = points.indices.filter { it % 2 == 1 }.map { points[it] * down }
    val reach = (mark.stroke?.width ?: 0) * longer / 2
    return MarkBox(
        (xs.min() + xs.max()) / 2, (ys.min() + ys.max()) / 2,
        (xs.max() - xs.min()) / 2 + reach, (ys.max() - ys.min()) / 2 + reach,
    )
}
