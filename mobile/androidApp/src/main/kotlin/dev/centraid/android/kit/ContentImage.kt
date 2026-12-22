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
import android.content.ContentResolver
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.util.Size
import androidx.compose.ui.platform.LocalContext
import android.graphics.BitmapFactory
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import java.io.File
import java.util.LinkedHashMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal val LocalContentImageCacheScope = compositionLocalOf { "" }

@Composable
public fun ContentImage(path: String, modifier: Modifier = Modifier, fit: Boolean = false, maxDimension: Int = 2048) {
    val scope = LocalContentImageCacheScope.current
    val resolver = LocalContext.current.contentResolver
    val bitmap = key(scope, path, maxDimension) {
        produceState<ImageBitmap?>(initialValue = null) {
            if (path.startsWith("content:")) {
                value = withContext(mediaReads) { mediaThumbnail(resolver, path, maxDimension)?.asImageBitmap() }
                return@produceState
            }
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

internal class LibraryThumbnails {
    private val scope = "library-${nextId.incrementAndGet()}"
    private var active = true
    private val locations = LinkedHashMap<String, String>(64, 0.75f, true)

    private fun key(ref: String, path: String, edge: Int) = "$scope\u0000$edge\u0000$ref\u0000$path"

    @Synchronized
    fun peek(ref: String, edge: Int, path: String? = null): ImageBitmap? {
        val known = locations[ref] ?: return null
        if (path != null && path != known) return null
        return contentImageCache[key(ref, known, edge)]
    }

    @Synchronized
    fun reconcile(ref: String, path: String?) {
        if (locations[ref] != path) locations.remove(ref)
    }

    suspend fun load(ref: String, path: String, edge: Int, decode: () -> ImageBitmap?): ImageBitmap? {
        peek(ref, edge, path)?.let { return it }
        val image = withContext(mediaReads) { decode() } ?: return null
        synchronized(this) {
            if (!active) return null
            locations[ref] = path
            while (locations.size > 128) locations.remove(locations.keys.first())
            contentImageCache[key(ref, path, edge)] = image
        }
        return image
    }

    @Synchronized
    fun close() {
        active = false
        locations.clear()
        contentImageCache.clearScope(scope)
    }

    private companion object {
        val nextId = java.util.concurrent.atomic.AtomicLong()
    }
}

@Composable
internal fun LibraryTile(cache: LibraryThumbnails, ref: String, path: String?, edge: Int, modifier: Modifier) {
    val resolver = LocalContext.current.contentResolver
    val image = key(cache, ref, path, edge) {
        produceState(initialValue = cache.peek(ref, edge, path)) {
            if (value == null && path != null) {
                value = cache.load(ref, path, edge) {
                    val bitmap = mediaThumbnail(resolver, path, edge) ?: return@load null
                    val longest = maxOf(bitmap.width, bitmap.height)
                    if (longest <= edge) bitmap.asImageBitmap() else {
                        val width = (bitmap.width * edge / longest).coerceAtLeast(1)
                        val height = (bitmap.height * edge / longest).coerceAtLeast(1)
                        Bitmap.createScaledBitmap(bitmap, width, height, true).asImageBitmap()
                    }
                }
            }
        }
    }
    image.value?.let {
        Image(bitmap = it, contentDescription = null, modifier = modifier.fillMaxSize(), contentScale = ContentScale.Crop)
    }
}

private val mediaReads = Dispatchers.IO.limitedParallelism(3)
private val mediaPath = Regex("content://media/[A-Za-z0-9_-]+/(images|video)/media/([0-9]+)")

internal fun mediaThumbnail(resolver: ContentResolver, path: String, edge: Int): Bitmap? {
    val match = mediaPath.matchEntire(path) ?: return null
    val id = match.groupValues[2].toLongOrNull() ?: return null
    if (edge <= 0) return null
    return try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            resolver.loadThumbnail(Uri.parse(path), Size(edge, edge), null)
        } else if (match.groupValues[1] == "video") {
            MediaStore.Video.Thumbnails.getThumbnail(resolver, id, MediaStore.Video.Thumbnails.MINI_KIND, null)
        } else {
            MediaStore.Images.Thumbnails.getThumbnail(resolver, id, MediaStore.Images.Thumbnails.MINI_KIND, null)
        }
    } catch (_: java.io.IOException) {
        null
    } catch (_: SecurityException) {
        null
    } catch (_: IllegalArgumentException) {
        null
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
