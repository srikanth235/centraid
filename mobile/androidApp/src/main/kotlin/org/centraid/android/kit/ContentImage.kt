package org.centraid.android.kit

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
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
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import android.os.CancellationSignal
import android.os.OperationCanceledException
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
import kotlinx.coroutines.suspendCancellableCoroutine

internal val LocalContentImageCacheScope = compositionLocalOf { "" }

internal const val TILE_IMAGE_MAX_DIMENSION = 512

@Composable
public fun ContentImage(
    path: String,
    modifier: Modifier = Modifier,
    fit: Boolean = false,
    /** A hairline around a white page, which nothing else sets off from a white card. */
    edged: Boolean = false,
    maxDimension: Int = 2048,
    revision: Any? = null,
    /** As wide as its place, and as tall as that makes it. */
    whole: Boolean = false,
    waiting: @Composable () -> Unit = {},
) {
    val scope = LocalContentImageCacheScope.current
    val resolver = LocalContext.current.contentResolver
    val bitmap = key(scope, path, maxDimension) {
        produceState<ImageBitmap?>(initialValue = null, revision) {
            if (path.startsWith("content:")) {
                val cacheKey = if (scope.isEmpty()) null else withContext(mediaReads) {
                    mediaStamp(resolver, path)?.let { "$scope\u0000$maxDimension\u0000$it\u0000$revision\u0000$path" }
                }
                val image = cacheKey?.let(contentImageCache::get)
                    ?: withContext(mediaReads) { mediaImage(resolver, path, maxDimension)?.asImageBitmap() }
                        ?.also { if (cacheKey != null) contentImageCache[cacheKey] = it }
                image?.let { value = it }
                return@produceState
            }
            val cacheKey = if (scope.isEmpty()) null else withContext(Dispatchers.IO) {
                val source = File(path)
                "$scope\u0000$maxDimension\u0000${source.length()}\u0000${source.lastModified()}\u0000$path"
            }
            val image = cacheKey?.let(contentImageCache::get)
                ?: loadContentImage(path) { decodeBoundedContentImage(it, maxDimension) }
                    ?.also { if (cacheKey != null) contentImageCache[cacheKey] = it }
            image?.let { value = it }
        }
    }
    if (bitmap.value == null) waiting()
    bitmap.value?.let { image ->
        val frame = if (whole) {
            Modifier.fillMaxWidth().aspectRatio(image.width.toFloat() / image.height)
        } else if (edged) {
            Modifier
                .fillMaxSize()
                .wrapContentSize()
                .aspectRatio(image.width.toFloat() / image.height)
                .border(KitGeometry.HAIRLINE, Surface.border)
        } else {
            Modifier.fillMaxSize()
        }
        Image(
            bitmap = image,
            // The mosaic is decoration over a count a screen reader already
            // reads ("19 photographs"); four unlabelled images announced one by
            // one would be four rows of nothing.
            contentDescription = null, // decorative
            modifier = modifier.then(frame),
            // CROP AND FILL, never fit. A mosaic cell is a fixed rectangle and
            // a fitted photograph would letterbox inside it — four cells with
            // four different grounds read as a broken grid.
            contentScale = if (fit) ContentScale.Fit else ContentScale.Crop,
        )
    }
}

/** The library's tiles. A [renewed] cache decodes each one again and shows the old bitmap until then. */
internal class LibraryThumbnails private constructor(
    private val scope: String,
    private val stale: MutableMap<String, String>,
) {
    constructor() : this("library-${nextId.incrementAndGet()}", HashMap())

    private var active = true
    private val locations = LinkedHashMap<String, String>(64, 0.75f, true)

    private fun key(ref: String, path: String, edge: Int) = "$scope\u0000$edge\u0000$ref\u0000$path"

    @Synchronized
    fun peek(ref: String, edge: Int, path: String? = null): ImageBitmap? {
        val known = locations[ref] ?: stale[ref] ?: return null
        if (path != null && path != known) return null
        return contentImageCache[key(ref, known, edge)]
    }

    @Synchronized
    fun reconcile(ref: String, path: String?) {
        if (locations[ref] != path) locations.remove(ref)
        if (stale[ref] != path) stale.remove(ref)
    }

    @Synchronized
    private fun fresh(ref: String, path: String, edge: Int): ImageBitmap? =
        if (locations[ref] == path) contentImageCache[key(ref, path, edge)] else null

    @Synchronized
    fun renewed(): LibraryThumbnails {
        active = false
        val shown = (stale.entries + locations.entries).toList().takeLast(MAX_LOCATIONS)
        return LibraryThumbnails(scope, shown.associateTo(HashMap()) { it.key to it.value })
    }

    suspend fun load(ref: String, path: String, edge: Int, decode: suspend () -> ImageBitmap?): ImageBitmap? {
        fresh(ref, path, edge)?.let { return it }
        val image = withContext(mediaReads) { decode() } ?: return null
        synchronized(this) {
            if (!active) return null
            locations[ref] = path
            stale.remove(ref)
            while (locations.size > MAX_LOCATIONS) locations.remove(locations.keys.first())
            contentImageCache[key(ref, path, edge)] = image
        }
        return image
    }

    @Synchronized
    fun close() {
        active = false
        locations.clear()
        stale.clear()
        contentImageCache.clearScope(scope)
    }

    private companion object {
        const val MAX_LOCATIONS = 128
        val nextId = java.util.concurrent.atomic.AtomicLong()
    }
}

internal fun decodeVaultTile(file: File, limit: Int): ImageBitmap? {
    val bounds = imageBounds(file) ?: return pdfPage(file, 0, limit)?.asImageBitmap()
    val bitmap = decodeSampled(file, contentImageSampleSize(bounds.first, bounds.second, limit)) ?: return null
    return squareTile(bitmap, limit)
}

internal fun squareTile(bitmap: Bitmap, limit: Int): ImageBitmap {
    val side = minOf(bitmap.width, bitmap.height)
    val square = Bitmap.createBitmap(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side)
    val tile = if (side <= limit) square else Bitmap.createScaledBitmap(square, limit, limit, true)
    tile.prepareToDraw()
    return tile.asImageBitmap()
}

@Composable
internal fun LibraryTile(
    cache: LibraryThumbnails,
    ref: String,
    path: String?,
    edge: Int,
    modifier: Modifier,
    beforeRead: suspend () -> Unit = {},
) {
    val resolver = LocalContext.current.contentResolver
    val image = key(cache, ref, path, edge) {
        produceState(initialValue = cache.peek(ref, edge, path)) {
            if (path != null) {
                cache.load(ref, path, edge) {
                    beforeRead()
                    if (path.startsWith("/")) {
                        decodeVaultTile(File(path), edge)
                    } else {
                        cancellableThumbnail { mediaThumbnail(resolver, path, edge, it) }?.let { squareTile(it, edge) }
                    }
                }?.let { value = it }
            }
        }
    }
    image.value?.let {
        Image(bitmap = it, contentDescription = null, modifier = modifier.fillMaxSize(), contentScale = ContentScale.Crop)
    }
}

private val mediaReads = Dispatchers.IO.limitedParallelism(3)
private val mediaPath = Regex("content://media/[A-Za-z0-9_-]+/(images|video)/media/([0-9]+)")

internal fun mediaImage(resolver: ContentResolver, path: String, maxDimension: Int): Bitmap? {
    val match = mediaPath.matchEntire(path) ?: return null
    if (maxDimension > TILE_IMAGE_MAX_DIMENSION && match.groupValues[1] == "images") {
        mediaRead { originalImage(resolver, Uri.parse(path), maxDimension) }?.let { return it }
    }
    return mediaThumbnail(resolver, path, maxDimension)
}

/** The picture at [path], a file of the vault's or one in the phone's library, no longer than [longest] pixels. */
internal suspend fun decodeContentPicture(resolver: ContentResolver, path: String, longest: Int): ImageBitmap? =
    if (path.startsWith("content:")) {
        withContext(mediaReads) { mediaImage(resolver, path, longest)?.asImageBitmap() }
    } else {
        loadContentImage(path) { decodeBoundedContentImage(it, longest) }
    }

private fun mediaStamp(resolver: ContentResolver, path: String): String? = mediaRead {
    resolver.query(
        Uri.parse(path),
        arrayOf(MediaStore.MediaColumns.DATE_MODIFIED, MediaStore.MediaColumns.SIZE),
        null,
        null,
        null,
    )?.use { if (it.moveToFirst()) "${it.getLong(0)}:${it.getLong(1)}" else null }
}

internal fun mediaOpens(resolver: ContentResolver, path: String): Boolean =
    mediaRead { resolver.openFileDescriptor(Uri.parse(path), "r")?.use { true } } == true

private fun <T> mediaRead(read: () -> T): T? = try {
    read()
} catch (_: java.io.IOException) {
    null
} catch (_: SecurityException) {
    null
} catch (_: IllegalArgumentException) {
    null
}

private fun originalImage(resolver: ContentResolver, uri: Uri, maxDimension: Int): Bitmap? {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        return ImageDecoder.decodeBitmap(ImageDecoder.createSource(resolver, uri)) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val longest = maxOf(info.size.width, info.size.height)
            if (longest > maxDimension) {
                decoder.setTargetSize(
                    (info.size.width.toLong() * maxDimension / longest).toInt().coerceAtLeast(1),
                    (info.size.height.toLong() * maxDimension / longest).toInt().coerceAtLeast(1),
                )
            }
        }
    }
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
    if (options.outWidth <= 0 || options.outHeight <= 0) return null
    options.inSampleSize = contentImageSampleSize(options.outWidth, options.outHeight, maxDimension)
    options.inJustDecodeBounds = false
    val decoded = resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) } ?: return null
    val orientation = resolver.openInputStream(uri)?.use {
        ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    }
    return transformed(decoded, exifTransform(orientation ?: ExifInterface.ORIENTATION_NORMAL))
}

private fun exifTransform(orientation: Int) = Matrix().apply {
    when (orientation) {
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> setScale(-1f, 1f)
        ExifInterface.ORIENTATION_ROTATE_180 -> setRotate(180f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> setScale(1f, -1f)
        ExifInterface.ORIENTATION_TRANSPOSE -> {
            setRotate(90f)
            postScale(-1f, 1f)
        }
        ExifInterface.ORIENTATION_ROTATE_90 -> setRotate(90f)
        ExifInterface.ORIENTATION_TRANSVERSE -> {
            setRotate(270f)
            postScale(-1f, 1f)
        }
        ExifInterface.ORIENTATION_ROTATE_270 -> setRotate(270f)
    }
}

private fun transformed(bitmap: Bitmap, matrix: Matrix): Bitmap =
    if (matrix.isIdentity) bitmap else Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)

private fun storedRotation(resolver: ContentResolver, path: String): Int =
    resolver.query(Uri.parse(path), arrayOf(MediaStore.Images.ImageColumns.ORIENTATION), null, null, null)?.use {
        if (it.moveToFirst()) it.getInt(0) else 0
    } ?: 0

internal suspend fun cancellableThumbnail(read: (CancellationSignal) -> Bitmap?): Bitmap? =
    suspendCancellableCoroutine { continuation ->
        val signal = CancellationSignal()
        continuation.invokeOnCancellation { signal.cancel() }
        if (continuation.isActive) {
            val bitmap = try {
                read(signal)
            } catch (_: OperationCanceledException) {
                null
            }
            continuation.resumeWith(Result.success(bitmap))
        }
    }

internal fun mediaThumbnail(
    resolver: ContentResolver,
    path: String,
    edge: Int,
    signal: CancellationSignal? = null,
): Bitmap? {
    val match = mediaPath.matchEntire(path) ?: return null
    val id = match.groupValues[2].toLongOrNull() ?: return null
    if (edge <= 0) return null
    return mediaRead {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            resolver.loadThumbnail(Uri.parse(path), Size(edge, edge), signal)
        } else if (match.groupValues[1] == "video") {
            MediaStore.Video.Thumbnails.getThumbnail(resolver, id, MediaStore.Video.Thumbnails.MINI_KIND, null)
        } else {
            MediaStore.Images.Thumbnails.getThumbnail(resolver, id, MediaStore.Images.Thumbnails.MINI_KIND, null)
                ?.let { uprightThumbnail(resolver, path, it) }
        }
    }
}

private fun uprightThumbnail(resolver: ContentResolver, path: String, bitmap: Bitmap): Bitmap {
    val degrees = storedRotation(resolver, path)
    return if (degrees == 90 || degrees == 180 || degrees == 270) {
        transformed(bitmap, Matrix().apply { setRotate(degrees.toFloat()) })
    } else {
        bitmap
    }
}

internal val contentImageCache = ContentImageCache(16L * 1024 * 1024)

internal class ContentImageCache(private val maxBytes: Long) {
    private data class Entry(val bitmap: ImageBitmap, val bytes: Long, val duration: String)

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
    fun poster(key: String): StoredPoster? = entries[key]?.let { StoredPoster(it.bitmap, it.duration) }

    operator fun set(key: String, bitmap: ImageBitmap) = put(key, bitmap, "")

    @Synchronized
    fun put(key: String, bitmap: ImageBitmap, duration: String) {
        if (bitmap.width <= 0 || bitmap.height <= 0 || maxBytes <= 0) return
        val pixels = bitmap.width.toLong() * bitmap.height
        if (pixels > maxBytes / 4) return
        val bytes = pixels * 4
        entries.remove(key)?.let { usedBytes -= it.bytes }
        entries[key] = Entry(bitmap, bytes, duration)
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
                page.onWhite(scaleOf(page.width, page.height))
            }
        }
    }
}.getOrNull()

internal fun PdfRenderer.Page.onWhite(scale: Float): Bitmap {
    val bitmap = Bitmap.createBitmap(
        (width * scale).toInt().coerceAtLeast(1),
        (height * scale).toInt().coerceAtLeast(1),
        Bitmap.Config.ARGB_8888,
    )
    bitmap.eraseColor(android.graphics.Color.WHITE)
    render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
    return bitmap
}
