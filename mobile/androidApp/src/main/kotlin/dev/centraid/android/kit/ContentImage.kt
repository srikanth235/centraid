package dev.centraid.android.kit

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import java.io.File
import java.util.LinkedHashMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * A PHOTOGRAPH FROM THE VAULT'S OWN FILE STORE (#1020, D-1020-DC1).
 *
 * The core answers a byte-door request with a PATH — a file inside this app's
 * own storage — rather than with bytes, so decoding and caching stay the
 * platform's and the core never buffers a photograph so a view can buffer it
 * again. This is the composable that opens one.
 *
 * **Decoded off the UI thread and cached across lazy-list exits.** The shared
 * least-recently-used cache is capped at 16 MiB; `produceState` holds each
 * composed result across recompositions.
 *
 * **A path that will not open draws nothing**, never a broken-image glyph: the
 * cell keeps its ground and the tile already says how many photographs there
 * are.
 */
internal val LocalContentImageCacheScope = compositionLocalOf { "" }

@Composable
public fun ContentImage(path: String, modifier: Modifier = Modifier, fit: Boolean = false, maxDimension: Int = 2048) {
    val scope = LocalContentImageCacheScope.current
    val bitmap = key(scope, path, maxDimension) {
        produceState<ImageBitmap?>(initialValue = null) {
            val cacheKey = if (scope.isEmpty()) null else withContext(Dispatchers.IO) {
                val source = File(path)
                "$scope\u0000$maxDimension\u0000${source.length()}\u0000${source.lastModified()}\u0000$path"
            }
            value = cacheKey?.let(contentImageCache::get)
                ?: loadContentImage(path) { decodeBoundedContentImage(it, maxDimension) }
                    ?.also { if (cacheKey != null) contentImageCache[cacheKey] = it }
        }
    }
    if (bitmap.value != null) {
        Image(
            bitmap = checkNotNull(bitmap.value),
            // The mosaic is decoration over a count a screen reader already
            // reads ("19 photographs"); four unlabelled images announced one by
            // one would be four rows of nothing.
            contentDescription = null, // decorative
            modifier = modifier.fillMaxSize(),
            // CROP AND FILL, never fit. A mosaic cell is a fixed rectangle and
            // a fitted photograph would letterbox inside it — four cells with
            // four different grounds read as a broken grid.
            contentScale = if (fit) ContentScale.Fit else ContentScale.Crop,
        )
    }
}

private val contentImageCache = ContentImageCache(16L * 1024 * 1024)

internal class ContentImageCache(private val maxBytes: Long) {
    private data class Entry(val bitmap: ImageBitmap, val bytes: Long)

    private val entries = LinkedHashMap<String, Entry>(16, 0.75f, true)
    private var usedBytes = 0L

    val sizeBytes: Long
        @Synchronized get() = usedBytes

    @Synchronized
    operator fun get(key: String): ImageBitmap? = entries[key]?.bitmap

    @Synchronized
    fun clearScope(scope: String) {
        if (scope.isEmpty()) return
        val prefix = "$scope\u0000"
        val iterator = entries.entries.iterator()
        while (iterator.hasNext()) {
            val entry = iterator.next()
            if (entry.key.startsWith(prefix)) {
                usedBytes -= entry.value.bytes
                iterator.remove()
            }
        }
    }

    @Synchronized
    fun clearPath(scope: String, path: String) {
        if (scope.isEmpty()) return
        val suffix = "\u0000$path"
        val iterator = entries.entries.iterator()
        while (iterator.hasNext()) {
            val entry = iterator.next()
            if (entry.key.startsWith("$scope\u0000") && entry.key.endsWith(suffix)) {
                usedBytes -= entry.value.bytes
                iterator.remove()
            }
        }
    }

    @Synchronized
    operator fun set(key: String, bitmap: ImageBitmap) {
        if (bitmap.width <= 0 || bitmap.height <= 0 || maxBytes <= 0) return
        val pixels = bitmap.width.toLong() * bitmap.height
        if (pixels > maxBytes / 4) return
        val bytes = pixels * 4
        entries.remove(key)?.let { usedBytes -= it.bytes }
        entries[key] = Entry(bitmap, bytes)
        usedBytes += bytes
        while (usedBytes > maxBytes) {
            val eldest = entries.entries.iterator()
            if (!eldest.hasNext()) break
            usedBytes -= eldest.next().value.bytes
            eldest.remove()
        }
    }
}

internal fun clearContentImageCacheScope(scope: String) = contentImageCache.clearScope(scope)

internal fun clearContentImageCachePath(scope: String, path: String) = contentImageCache.clearPath(scope, path)

internal suspend fun loadContentImage(
    path: String,
    decode: (String) -> ImageBitmap? = { decodeBoundedContentImage(it) },
): ImageBitmap? = withContext(Dispatchers.IO) { runCatching { decode(path) }.getOrNull() }

internal fun contentImageSampleSize(width: Int, height: Int, maxDimension: Int = 2048): Int {
    if (width <= 0 || height <= 0 || maxDimension <= 0) return 1
    var sample = 1
    while (width / sample > maxDimension || height / sample > maxDimension) {
        sample *= 2
    }
    return sample
}

private fun decodeBoundedContentImage(path: String, maxDimension: Int = 2048): ImageBitmap? {
    val file = File(path)
    val bounds = imageBounds(file) ?: return pdfPage(file, 0)?.asImageBitmap()
    return decodeSampled(file, contentImageSampleSize(bounds.first, bounds.second, maxDimension))
        ?.also { it.prepareToDraw() }
        ?.asImageBitmap()
}

internal fun imageBounds(file: File): Pair<Int, Int>? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.absolutePath, bounds)
    return if (bounds.outWidth > 0 && bounds.outHeight > 0) bounds.outWidth to bounds.outHeight else null
}

internal fun decodeSampled(file: File, sample: Int): Bitmap? = BitmapFactory.decodeFile(
    file.absolutePath,
    BitmapFactory.Options().apply {
        inSampleSize = sample
        inPreferredConfig = Bitmap.Config.ARGB_8888
    },
)

/** How many pages the PDF at [file] has; 0 when it is not one. */
internal fun pdfPageCount(file: File): Int = runCatching {
    ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
        PdfRenderer(fd).use { it.pageCount }
    }
}.getOrDefault(0)

/** One page of the PDF at [file] on white, its longest side [longest] pixels; null when it is not one. */
internal fun pdfPage(file: File, index: Int, longest: Int = 1600): Bitmap? =
    renderPdfPage(file, index) { width, height -> longest.toFloat() / maxOf(width, height) }

internal fun renderPdfPage(file: File, index: Int, scaleOf: (Int, Int) -> Float): Bitmap? = runCatching {
    ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
        PdfRenderer(fd).use { renderer ->
            if (index !in 0 until renderer.pageCount) return@use null
            renderer.openPage(index).use { page ->
                val scale = scaleOf(page.width, page.height)
                val bitmap = Bitmap.createBitmap(
                    (page.width * scale).toInt().coerceAtLeast(1),
                    (page.height * scale).toInt().coerceAtLeast(1),
                    Bitmap.Config.ARGB_8888,
                )
                bitmap.eraseColor(android.graphics.Color.WHITE)
                page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                bitmap
            }
        }
    }
}.getOrNull()
