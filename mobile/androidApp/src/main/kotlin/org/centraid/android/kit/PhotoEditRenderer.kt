package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapRegionDecoder
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorSpace
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import androidx.exifinterface.media.ExifInterface
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellPicked
import centraid.core.v1.ShellPickedItem
import centraid.core.v1.ShellRenderEdit
import java.io.File
import java.io.FileInputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import kotlin.coroutines.coroutineContext
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.supervisorScope
import kotlinx.coroutines.withContext
import org.centraid.android.session.LibraryRoll
import org.centraid.android.session.Stage
import org.centraid.core.CentraidCore

private const val JPEG_QUALITY = 92
private const val BAND_PIXELS = 4_000_000
private const val BAND_MARGIN = 2
private const val MOST_WHOLE_PIXELS = 24_000_000L

/** Reads one part of a photo at a time. */
internal interface PhotoRegions : AutoCloseable {
    fun read(area: Rect, options: BitmapFactory.Options): Bitmap?
}

/** Null when the phone can only read the photo whole. */
private fun phoneRegions(held: ParcelFileDescriptor): PhotoRegions? {
    @Suppress("DEPRECATION")
    val decoder = runCatching { BitmapRegionDecoder.newInstance(held.fileDescriptor, false) }.getOrNull() ?: return null
    return object : PhotoRegions {
        override fun read(area: Rect, options: BitmapFactory.Options): Bitmap? = decoder.decodeRegion(area, options)
        override fun close() = decoder.recycle()
    }
}

/** Where the original's bytes are: a file the vault holds, or a row of the phone's own library. */
internal class EditOriginal(
    private val context: Context,
    val uri: Uri,
    val regions: (ParcelFileDescriptor) -> PhotoRegions? = ::phoneRegions,
) {
    fun open(): ParcelFileDescriptor =
        if (uri.scheme == "file") {
            ParcelFileDescriptor.open(File(requireNotNull(uri.path)), ParcelFileDescriptor.MODE_READ_ONLY)
        } else {
            context.contentResolver.openFileDescriptor(uri, "r") ?: throw FileNotFoundException("no original")
        }

    fun orientation(): Int = open().use { held ->
        FileInputStream(held.fileDescriptor).use {
            ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        }
    }

    fun looks(): BitmapFactory.Options = BitmapFactory.Options().apply {
        inJustDecodeBounds = true
        open().use { BitmapFactory.decodeFileDescriptor(it.fileDescriptor, null, this) }
    }

    companion object {
        fun of(context: Context, edit: ShellRenderEdit): EditOriginal? = when {
            edit.path.isNotEmpty() == edit.os_ref.isNotEmpty() -> null
            edit.path.isNotEmpty() -> EditOriginal(context, Uri.fromFile(File(edit.path)))
            else -> LibraryRoll.uriOf(edit.os_ref)?.let { EditOriginal(context, it) }
        }
    }
}

/** The finished frame, its original read a few rows at a time and never held whole. */
internal suspend fun drawEdit(original: EditOriginal, edit: ShellRenderEdit, atOnce: Int = BAND_PIXELS): Bitmap {
    val looks = original.looks()
    if (looks.outWidth <= 0 || looks.outHeight <= 0) throw FileNotFoundException("not a photo")
    val stored = PhotoSize(looks.outWidth, looks.outHeight)
    val (upright, photo) = PhotoEditPlan.upright(original.orientation(), stored)
    val plan = PhotoEditPlan.of(edit)
    val finished = if (edit.out_width > 0 && edit.out_height > 0) {
        PhotoSize(edit.out_width, edit.out_height)
    } else {
        plan.saved(photo, video = false)
    }
    val placed = Matrix(upright).apply { postConcat(plan.placement(photo, finished)) }
    val colours = PhotoColours.of(edit.colours)
    val space = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) savedSpace(looks, colours.unchanged) else null
    val drawn = blank(finished, space)
    try {
        val canvas = Canvas(drawn)
        canvas.drawColor(Color.WHITE)
        original.open().use { held ->
            val regions = original.regions(held)
            if (regions == null) {
                drawWhole(held, stored, placed, space, canvas)
            } else {
                regions.use { drawBands(it, stored, placed, space, canvas, atOnce) }
            }
        }
        val work = coroutineContext
        colours.colour(drawn) { work.ensureActive() }
        drawMarks(edit.drawing, canvas, finished.width.toFloat(), finished.height.toFloat())
        return drawn
    } catch (failure: Throwable) {
        drawn.recycle()
        throw failure
    }
}

private class BandDrawing(placed: Matrix, space: ColorSpace?, private val stored: PhotoSize, private val canvas: Canvas) {
    private val placed = Matrix(placed)
    private val paint: Paint
    val options = BitmapFactory.Options().apply {
        inPreferredConfig = Bitmap.Config.ARGB_8888
        inSampleSize = 1
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) inPreferredColorSpace = space
    }

    init {
        val values = FloatArray(9).also(placed::getValues)
        val sides = listOf(Matrix.MSCALE_X, Matrix.MSKEW_X, Matrix.MSKEW_Y, Matrix.MSCALE_Y).map { values[it] }
        paint = Paint(if (sides.all { it in setOf(-1f, 0f, 1f) }) 0 else Paint.FILTER_BITMAP_FLAG)
        val grown = hypot(values[Matrix.MSCALE_X], values[Matrix.MSKEW_Y])
        while (options.inSampleSize * 2 * grown <= 1f) options.inSampleSize *= 2
    }

    /** Draws [band], which holds the rows of [read], where the rows of [shown] go. */
    fun draw(band: Bitmap, read: Rect, shown: Rect) {
        canvas.save()
        canvas.concat(placed)
        canvas.clipRect(shown)
        canvas.drawBitmap(band, null, read, paint)
        canvas.restore()
        band.recycle()
    }

    fun whole() = Rect(0, 0, stored.width, stored.height)
}

private fun drawWhole(held: ParcelFileDescriptor, stored: PhotoSize, placed: Matrix, space: ColorSpace?, canvas: Canvas) {
    val drawing = BandDrawing(placed, space, stored, canvas)
    val options = drawing.options
    while (stored.width.toLong() / options.inSampleSize * (stored.height / options.inSampleSize) > MOST_WHOLE_PIXELS) options.inSampleSize *= 2
    val photo = BitmapFactory.decodeFileDescriptor(held.fileDescriptor, null, options) ?: throw FileNotFoundException("not a photo")
    drawing.draw(photo, drawing.whole(), drawing.whole())
}

/** Each band is read a little higher than it is shown, so a turned photo has no seams. */
private suspend fun drawBands(regions: PhotoRegions, stored: PhotoSize, placed: Matrix, space: ColorSpace?, canvas: Canvas, atOnce: Int) {
    val drawing = BandDrawing(placed, space, stored, canvas)
    val sample = drawing.options.inSampleSize
    val rows = max(atOnce.toLong() * sample * sample / stored.width, sample.toLong()).toInt() / sample * sample
    val margin = BAND_MARGIN * sample
    for (top in 0 until stored.height step rows) {
        coroutineContext.ensureActive()
        val bottom = min(stored.height, top + rows)
        val read = Rect(0, max(0, top - margin), stored.width, min(stored.height, bottom + margin))
        val band = regions.read(read, drawing.options) ?: throw FileNotFoundException("not a photo")
        drawing.draw(band, read, Rect(0, top, stored.width, bottom))
    }
}


private fun savedSpace(looks: BitmapFactory.Options, kept: Boolean): ColorSpace? {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return null
    val own = looks.outColorSpace as? ColorSpace.Rgb
    return own?.takeIf { kept && it.transferParameters != null } ?: ColorSpace.get(ColorSpace.Named.SRGB)
}

private fun blank(size: PhotoSize, space: ColorSpace?): Bitmap =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && space != null) {
        Bitmap.createBitmap(size.width, size.height, Bitmap.Config.ARGB_8888, false, space)
    } else {
        Bitmap.createBitmap(size.width, size.height, Bitmap.Config.ARGB_8888).apply { setHasAlpha(false) }
    }

/** The renders under way, by their job, so one can be stopped. */
internal object PhotoEditJobs {
    private val jobs = ConcurrentHashMap<String, Deferred<ShellEffectResult>>()

    fun stop(job: String) {
        jobs.remove(job)?.cancel()
    }

    suspend fun run(job: String, work: suspend () -> ShellEffectResult): ShellEffectResult = supervisorScope {
        val made = async { work() }
        jobs[job] = made
        try {
            made.await()
        } catch (cancelled: CancellationException) {
            if (!isActive) throw cancelled
            failedEdit(EffectReason.CANCELLED)
        } finally {
            jobs.remove(job, made)
        }
    }
}

private fun failedEdit(reason: String) =
    ShellEffectResult(failed = ShellFailed(reason = reason, cancelled = reason == EffectReason.CANCELLED))

/** Makes the edited copy beside the original, which it never writes to, and hands it to the core's staging. */
internal suspend fun renderPhotoEdit(context: Context, core: CentraidCore, edit: ShellRenderEdit): ShellEffectResult {
    if (edit.cancel) {
        PhotoEditJobs.stop(edit.job_id)
        return failedEdit(EffectReason.CANCELLED)
    }
    return PhotoEditJobs.run(edit.job_id) {
        withContext(Dispatchers.IO) {
            val original = EditOriginal.of(context, edit) ?: return@withContext failedEdit(EffectReason.UNREADABLE)
            val folder = File(context.cacheDir, "shared-copies/edits").apply { mkdirs() }
            var target: File? = null
            try {
                val made = File.createTempFile("edit-", ".jpg", folder).also { target = it }
                val drawn = drawEdit(original, edit)
                try {
                    made.outputStream().use {
                        if (!drawn.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, it)) throw IOException("no photo written")
                    }
                } finally {
                    drawn.recycle()
                }
                coroutineContext.ensureActive()
                staged(core, edit, made, "image/jpeg")
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: FileNotFoundException) {
                failedEdit(EffectReason.UNREADABLE)
            } catch (_: SecurityException) {
                failedEdit(EffectReason.UNREADABLE)
            } catch (failure: IOException) {
                val full = context.cacheDir.usableSpace < LEAST_ROOM
                failedEdit(if (full) EffectReason.STORAGE_FULL else failure.writeFailureReason(EffectReason.FAILED))
            } catch (_: OutOfMemoryError) {
                failedEdit(EffectReason.FAILED)
            } catch (_: RuntimeException) {
                failedEdit(EffectReason.FAILED)
            } finally {
                target?.delete()
            }
        }
    }
}

private const val LEAST_ROOM = 64L * 1024 * 1024

private suspend fun staged(core: CentraidCore, edit: ShellRenderEdit, made: File, type: String): ShellEffectResult {
    val outcome = made.inputStream().use { Stage.stage(core, type, made.length(), read = Stage.slices(it)) }
    return when (outcome) {
        is Stage.Outcome.Staged -> ShellEffectResult(
            picked = ShellPicked(
                items = listOf(
                    ShellPickedItem(
                        stage_handle = outcome.handle,
                        name = edit.name,
                        media_type = type,
                        size = outcome.handle.byte_size,
                    ),
                ),
            ),
        )
        is Stage.Outcome.Refused -> failedEdit(if (outcome.full) EffectReason.STORAGE_FULL else EffectReason.FAILED)
    }
}
