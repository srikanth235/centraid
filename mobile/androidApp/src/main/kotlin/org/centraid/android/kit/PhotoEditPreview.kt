package org.centraid.android.kit

import android.content.ContentResolver
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.net.Uri
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.exifinterface.media.ExifInterface
import java.io.File
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext

private const val READ_PIXELS = 4_000_000L

/** A small upright copy of a photo in sRGB, coloured by the same steps as the saved file. */
internal class PhotoPreviewPixels private constructor(val own: Bitmap) {
    val size = PhotoSize(own.width, own.height)
    private val pixels = IntArray(own.width * own.height).also { own.getPixels(it, 0, own.width, 0, 0, own.width, own.height) }

    fun coloured(colours: PhotoColours, onto: Bitmap? = null): Bitmap {
        if (colours.unchanged) return own
        val made = onto ?: Bitmap.createBitmap(own.width, own.height, Bitmap.Config.ARGB_8888)
        val copy = pixels.copyOf()
        colours.colour(copy)
        made.setPixels(copy, 0, own.width, 0, 0, own.width, own.height)
        return made
    }

    fun brightness(): List<Int> = PhotoColours.brightness(own)

    companion object {
        /** No longer than [edge]; null when the photo cannot be read. */
        suspend fun load(media: ContentResolver, path: String, edge: Int): PhotoPreviewPixels? = withContext(Dispatchers.IO) {
            try {
                val read = if (isFilm(path)) {
                    filmFrame(media, Uri.parse(path), edge) ?: return@withContext null
                } else if (path.startsWith("content:")) {
                    renderOrientedPageBitmap(media, Uri.parse(path), READ_PIXELS)
                } else {
                    renderOrientedPageBitmap(File(path), READ_PIXELS)
                }
                PhotoPreviewPixels(opaque(read, edge))
            } catch (_: java.io.IOException) {
                null
            } catch (_: RuntimeException) {
                null
            } catch (_: OutOfMemoryError) {
                null
            }
        }

        private fun opaque(read: Bitmap, edge: Int): Bitmap {
            val scale = edge.toFloat() / max(read.width, read.height)
            if (scale >= 1f && !read.hasAlpha()) return read
            val wide = if (scale < 1f) max(1, (read.width * scale).roundToInt()) else read.width
            val high = if (scale < 1f) max(1, (read.height * scale).roundToInt()) else read.height
            val small = Bitmap.createScaledBitmap(read, wide, high, true)
            if (small !== read) read.recycle()
            if (!small.hasAlpha()) return small
            val made = Bitmap.createBitmap(wide, high, Bitmap.Config.ARGB_8888)
            Canvas(made).apply {
                drawColor(Color.WHITE)
                drawBitmap(small, 0f, 0f, null)
            }
            made.setHasAlpha(false)
            small.recycle()
            return made
        }

        /** The upright pixels of the whole photo, as its file says them. */
        suspend fun measured(media: ContentResolver, path: String): PhotoSize? = withContext(Dispatchers.IO) {
            runCatching {
                val library = path.startsWith("content:")
                val looks = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                val turned = if (library) {
                    media.openInputStream(Uri.parse(path)).use { BitmapFactory.decodeStream(it, null, looks) }
                    media.openInputStream(Uri.parse(path)).use { ExifInterface(requireNotNull(it)) }
                } else {
                    BitmapFactory.decodeFile(path, looks)
                    ExifInterface(path)
                }.getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
                PhotoEditPlan.upright(turned, PhotoSize(looks.outWidth, looks.outHeight)).second
            }.getOrNull()?.takeIf { it.width > 0 && it.height > 0 }
        }
    }
}

/** The photo being edited: read once, then coloured off the main thread, no more than once a frame. */
@Stable
internal class PhotoEditPreview {
    var pixels by mutableStateOf<PhotoPreviewPixels?>(null)
        private set
    var image by mutableStateOf<Bitmap?>(null)
        private set
    var failed by mutableStateOf(false)
        private set
    private val wanted = MutableStateFlow<PhotoColours?>(null)
    private val spare = arrayOfNulls<Bitmap>(2)

    fun loaded(found: PhotoPreviewPixels?) {
        pixels = found
        failed = found == null
        spare.fill(null)
        if (found == null) image = null
    }

    fun show(colours: PhotoColours) {
        wanted.value = colours
    }

    suspend fun keepUp() {
        val pixels = pixels ?: return
        var shown: PhotoColours? = null
        var turn = 0
        while (true) {
            val next = wanted.first { it != null && it !== shown } ?: continue
            val onto = spare[turn]
            val made = withContext(Dispatchers.Default) { pixels.coloured(next, onto) }
            if (made !== pixels.own) {
                spare[turn] = made
                turn = 1 - turn
            }
            image = made
            shown = next
            withFrameNanos { }
        }
    }
}
