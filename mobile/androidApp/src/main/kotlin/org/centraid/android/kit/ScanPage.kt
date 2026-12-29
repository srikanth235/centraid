package org.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import androidx.compose.ui.geometry.Offset
import kotlin.math.roundToInt
import kotlin.math.sqrt

internal data class ScanFrame(val corners: List<Offset>) {
    fun moving(index: Int, point: Offset): ScanFrame {
        val moved = corners.toMutableList()
        moved[index] = Offset(point.x.coerceIn(0f, 1f), point.y.coerceIn(0f, 1f))
        return ScanFrame(moved).takeIf { it.valid() } ?: this
    }

    fun valid(): Boolean = corners.size == 4 && corners.indices.all { i ->
        val a = corners[(i + 1) % 4] - corners[i]
        val b = corners[(i + 2) % 4] - corners[(i + 1) % 4]
        a.x * b.y - a.y * b.x >= 0.025f
    }

    companion object {
        val full = ScanFrame(listOf(Offset.Zero, Offset(1f, 0f), Offset(1f, 1f), Offset(0f, 1f)))
    }
}

private fun luminance(pixel: Int): Int =
    (Color.red(pixel) * 77 + Color.green(pixel) * 150 + Color.blue(pixel) * 29) shr 8

internal fun detectScanFrame(bitmap: Bitmap): ScanFrame {
    val scale = minOf(1f, 320f / maxOf(bitmap.width, bitmap.height))
    val w = (bitmap.width * scale).roundToInt()
    val h = (bitmap.height * scale).roundToInt()
    if (minOf(w, h) < 16) return ScanFrame.full
    val small = Bitmap.createScaledBitmap(bitmap, w, h, true)
    val pixels = IntArray(w * h)
    small.getPixels(pixels, 0, w, 0, 0, w, h)
    if (small !== bitmap) small.recycle()
    val histogram = IntArray(256)
    for (i in pixels.indices) {
        pixels[i] = luminance(pixels[i])
        histogram[pixels[i]]++
    }
    val threshold = pageThreshold(histogram, pixels.size) ?: return ScanFrame.full
    val visited = BooleanArray(pixels.size)
    val queue = IntArray(pixels.size)
    var best = pixels.size / 8
    var result = ScanFrame.full
    for (start in pixels.indices) {
        if (visited[start] || pixels[start] < threshold) continue
        var size = 0
        fun add(i: Int) {
            if (!visited[i] && pixels[i] >= threshold) {
                visited[i] = true
                queue[size++] = i
            }
        }
        add(start)
        var n = 0
        while (n < size) {
            val i = queue[n++]
            if (i % w > 0) add(i - 1)
            if (i % w < w - 1) add(i + 1)
            if (i >= w) add(i - w)
            if (i + w < pixels.size) add(i + w)
        }
        if (size <= best) continue
        val corners = listOf(-1 to -1, 1 to -1, 1 to 1, -1 to 1).map { (dx, dy) ->
            val index = (0 until size).maxBy { dx * (queue[it] % w) + dy * (queue[it] / w) }
            val i = queue[index]
            Offset(((i % w) + if (dx > 0) 1 else 0).toFloat() / w, ((i / w) + if (dy > 0) 1 else 0).toFloat() / h)
        }
        val frame = ScanFrame(corners)
        if (!frame.valid()) continue
        val area = corners.indices.sumOf { i ->
            val p = corners[i]
            val q = corners[(i + 1) % 4]
            (p.x * q.y - p.y * q.x).toDouble()
        } / 2
        if (area > 0.97 || size / (area * pixels.size) !in 0.60..1.12) continue
        if (corners.count { (x, y) -> (x == 0f || x == 1f) && (y == 0f || y == 1f) } >= 2) continue
        best = size
        result = frame
    }
    return result
}

private fun pageThreshold(histogram: IntArray, count: Int): Int? {
    val total = histogram.indices.sumOf { it * histogram[it] }
    var sum = 0
    var dark = 0
    var score = 0.0
    var threshold: Int? = null
    for (i in histogram.indices) {
        dark += histogram[i]
        sum += histogram[i] * i
        val light = count - dark
        if (dark < count / 25 || light < count / 8) continue
        val paper = (total - sum).toDouble() / light
        val background = sum.toDouble() / dark
        val contrast = paper - background
        val variance = contrast * contrast * light * dark
        if (contrast >= 32 && paper >= 110 && variance > score) {
            score = variance
            threshold = (background + contrast * 0.45).roundToInt()
        }
    }
    return threshold
}

internal fun cleanScanPage(source: Bitmap, frame: ScanFrame): Bitmap {
    require(frame.valid())
    val corners = frame.corners.map { Offset(it.x * source.width, it.y * source.height) }
    fun side(i: Int, j: Int) = (corners[i] - corners[j]).getDistance()
    val width = maxOf(side(0, 1), side(2, 3))
    val height = maxOf(side(0, 3), side(1, 2))
    val scale = minOf(1f, sqrt(source.width.toFloat() * source.height / (width * height)))
    val w = (width * scale).roundToInt().coerceAtLeast(1)
    val h = (height * scale).roundToInt().coerceAtLeast(1)
    val matrix = Matrix()
    val src = corners.flatMap { listOf(it.x, it.y) }.toFloatArray()
    val dst = floatArrayOf(0f, 0f, w.toFloat(), 0f, w.toFloat(), h.toFloat(), 0f, h.toFloat())
    check(matrix.setPolyToPoly(src, 0, dst, 0, 4))
    val result = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
    Canvas(result).apply {
        drawColor(Color.WHITE)
        drawBitmap(source, matrix, Paint(Paint.FILTER_BITMAP_FLAG))
    }
    levelPaper(result)
    return result
}

private fun levelPaper(bitmap: Bitmap) {
    val w = bitmap.width
    val h = bitmap.height
    val cell = maxOf(16, maxOf(w, h) / 24)
    val columns = (w + cell - 1) / cell
    val rows = (h + cell - 1) / cell
    val histogram = Array(columns * rows) { IntArray(256) }
    val line = IntArray(w)
    for (y in 0 until h step 3) {
        bitmap.getPixels(line, 0, w, 0, y, w, 1)
        val row = (y / cell) * columns
        for (x in 0 until w step 3) histogram[row + x / cell][luminance(line[x])]++
    }
    val gain = histogram.map { tile ->
        val target = tile.sum() / 5
        var bright = 255
        var seen = tile[bright]
        while (seen < target && bright > 0) seen += tile[--bright]
        (251f / bright.coerceAtLeast(145)).coerceAtLeast(1f)
    }
    fun interpolate(row: Int, x: Int, fraction: Float): Float {
        val i = row * columns + x
        return gain[i] + fraction * (gain[row * columns + minOf(x + 1, columns - 1)] - gain[i])
    }
    for (y in 0 until h) {
        bitmap.getPixels(line, 0, w, 0, y, w, 1)
        val row = (y.toFloat() / cell - 0.5f).coerceAtLeast(0f)
        val top = row.toInt()
        val bottom = minOf(top + 1, rows - 1)
        for (x in line.indices) {
            val col = (x.toFloat() / cell - 0.5f).coerceAtLeast(0f)
            val a = interpolate(top, col.toInt(), col % 1)
            val b = interpolate(bottom, col.toInt(), col % 1)
            val factor = a + (b - a) * (row - top)
            val pixel = line[x]
            line[x] = Color.rgb(
                (Color.red(pixel) * factor).toInt().coerceAtMost(255),
                (Color.green(pixel) * factor).toInt().coerceAtMost(255),
                (Color.blue(pixel) * factor).toInt().coerceAtMost(255),
            )
        }
        bitmap.setPixels(line, 0, w, 0, y, w, 1)
    }
}
