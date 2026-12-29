package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Matrix
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellPicked
import centraid.core.v1.ShellPickedItem
import centraid.core.v1.ShellRenderEdit
import org.centraid.android.backup.LibraryRefs
import org.centraid.android.session.LibraryRoll
import org.centraid.android.session.Stage
import org.centraid.core.CentraidCore
import java.io.File
import kotlin.math.floor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val MAX_EDIT_PIXELS = 24_000_000L
private const val MAX_EDIT_BYTES = 500_000_000L
private const val JPEG_QUALITY = 92

/** The pixels to read for a picture saved small: twice its size once cropped, so one step down is smooth. */
internal fun sourcePixels(edit: ShellRenderEdit): Long {
    if (edit.out_width <= 0 || edit.out_height <= 0) return MAX_EDIT_PIXELS
    val shown = (edit.crop_w_milli / 1000.0).coerceIn(0.1, 1.0) * (edit.crop_h_milli / 1000.0).coerceIn(0.1, 1.0)
    return (4.0 * edit.out_width * edit.out_height / shown).toLong().coerceIn(1L, MAX_EDIT_PIXELS)
}

internal data class CropPixels(val x: Int, val y: Int, val w: Int, val h: Int)

/** Whole pixels, rounded half up and kept inside the frame, at least a tenth of each side. Matches iOS. */
internal fun cropPixels(edit: ShellRenderEdit, width: Int, height: Int): CropPixels {
    fun halfUp(value: Double) = floor(value + 0.5).toInt()
    val cw = (edit.crop_w_milli / 1000.0).coerceIn(0.1, 1.0)
    val ch = (edit.crop_h_milli / 1000.0).coerceIn(0.1, 1.0)
    val cx = (edit.crop_x_milli / 1000.0).coerceIn(0.0, 1.0 - cw)
    val cy = (edit.crop_y_milli / 1000.0).coerceIn(0.0, 1.0 - ch)
    val w = halfUp(cw * width).coerceIn(1, width)
    val h = halfUp(ch * height).coerceIn(1, height)
    return CropPixels(halfUp(cx * width).coerceIn(0, width - w), halfUp(cy * height).coerceIn(0, height - h), w, h)
}

private fun drawEdit(edit: ShellRenderEdit, source: Bitmap, target: File) {
    var image = source
    fun replace(next: Bitmap) {
        if (next !== image) image.recycle()
        image = next
    }
    try {
        val degrees = (edit.quarters % 4) * 90f + edit.straighten
        val matrix = Matrix().apply {
            if (edit.flip_horizontal) postScale(-1f, 1f)
            postRotate(degrees)
        }
        if (!matrix.isIdentity) replace(Bitmap.createBitmap(image, 0, 0, image.width, image.height, matrix, true))
        val crop = cropPixels(edit, image.width, image.height)
        replace(Bitmap.createBitmap(image, crop.x, crop.y, crop.w, crop.h))
        if (edit.out_width > 0 && edit.out_height > 0) {
            replace(Bitmap.createScaledBitmap(image, edit.out_width, edit.out_height, true))
        }
        target.outputStream().use { check(image.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, it)) }
    } finally {
        image.recycle()
    }
}

/** Draw the editor's plan over the local image and hand the new JPEG to core-owned staging. */
internal suspend fun renderPhotoEdit(context: Context, core: CentraidCore, edit: ShellRenderEdit): ShellEffectResult =
    withContext(Dispatchers.IO) {
        val directory = File(context.cacheDir, "shared-copies/edits").apply { mkdirs() }
        var target: File? = null
        try {
            if (edit.path.isNotEmpty() == edit.os_ref.isNotEmpty()) {
                return@withContext ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
            }
            val drawn = File.createTempFile("edit-", ".jpg", directory).also { target = it }
            val original = if (edit.path.isNotEmpty()) {
                val file = File(edit.path)
                if (file.isFile && file.length() in 1..MAX_EDIT_BYTES) {
                    renderOrientedPageBitmap(file, sourcePixels(edit))
                } else {
                    null
                }
            } else {
                libraryUri(edit.os_ref)?.let { uri ->
                    renderOrientedPageBitmap(context.contentResolver, uri, sourcePixels(edit))
                }
            } ?: return@withContext ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
            drawEdit(edit, original, drawn)
            val staged = drawn.inputStream().use { input ->
                Stage.stage(core, "image/jpeg", drawn.length(), read = Stage.slices(input))
            }
            when (staged) {
                is Stage.Outcome.Staged -> ShellEffectResult(
                    picked = ShellPicked(items = listOf(ShellPickedItem(
                        stage_handle = staged.handle,
                        name = edit.name,
                        media_type = "image/jpeg",
                        size = staged.handle.byte_size,
                    ))),
                )
                is Stage.Outcome.Refused -> ShellEffectResult(
                    failed = ShellFailed(reason = if (staged.full) EffectReason.TOO_LARGE else EffectReason.UNWRITABLE),
                )
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: OutOfMemoryError) {
            ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        } catch (_: Exception) {
            ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        } finally {
            target?.delete()
        }
    }

private fun libraryUri(osRef: String): android.net.Uri? {
    val row = LibraryRefs.row(osRef) ?: return null
    if (row.video) return null
    return LibraryRoll.uriOf(osRef)
}
