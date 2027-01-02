package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.graphics.pdf.PdfDocument
import android.media.ExifInterface
import android.net.Uri
import androidx.core.content.FileProvider
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellPicked
import centraid.core.v1.ShellPickedItem
import org.centraid.android.session.ShareCopyCache
import org.centraid.android.session.Stage
import org.centraid.core.CentraidCore
import org.centraid.design.KitWords
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal enum class ScanNextAction {
    ADD_PAGE,
    RETAKE,
    FINISH,
    CANCEL,
}

internal const val MAX_SCAN_PAGES: Int = 32

internal suspend fun captureDocument(
    context: Context,
    core: CentraidCore,
    capture: suspend (Uri) -> Boolean,
    temporary: Boolean = false,
    askNextPage: suspend (Int, ScanReview) -> ScanNextAction,
): ShellEffectResult {
    val directory = ShareCopyCache.captures(context)
    if (!directory.exists() && !directory.mkdirs()) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
    }
    val photos = mutableListOf<File>()
    val pdf = try {
        File.createTempFile("scan-doc-", ".pdf", directory)
    } catch (failure: IOException) {
        return scanFailure(failure.writeFailureReason(EffectReason.UNWRITABLE))
    }
    try {
        val frames = mutableListOf<ScanFrame?>()
        var retake: ScanReview? = null
        while (frames.size < MAX_SCAN_PAGES) {
            val photo = File.createTempFile("scan-page-", ".jpg", directory)
            photos.add(photo)
            val photoUri = FileProvider.getUriForFile(context, context.packageName + ".photocopies", photo)
            val taken = capture(photoUri)
            val candidate = if (taken) withContext(Dispatchers.IO) {
                try {
                    scanReview(photo)
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    null
                }
            } else null
            val review = if (candidate != null) {
                if (retake != null) photos.removeAt(photos.lastIndex - 1).delete()
                candidate
            } else {
                photos.removeAt(photos.lastIndex).delete()
                if (photos.isEmpty()) return if (taken) scanFailure(EffectReason.UNREADABLE) else cancelledScan()
                retake ?: withContext(Dispatchers.IO) {
                    val previous = frames.removeAt(frames.lastIndex)
                    scanReview(photos.last()).apply {
                        clean = previous != null
                        if (previous != null) frame = previous
                    }
                }
            }
            val action = askNextPage(photos.size, review)
            if (action == ScanNextAction.CANCEL) return cancelledScan()
            if (action == ScanNextAction.RETAKE) {
                retake = review
                continue
            }
            retake = null
            frames.add(review.frame.takeIf { review.clean })
            if (action == ScanNextAction.FINISH) break
        }
        return withContext(Dispatchers.IO) {
            try {
                createMultiPagePdf(photos, pdf, frames)
                if (temporary) {
                    return@withContext copyToRead(context, pdf, KitWords.DOC_SCAN_DEFAULT_FILENAME, "application/pdf")
                }
                val staged = FileInputStream(pdf).use { input ->
                    Stage.stage(core, "application/pdf", pdf.length(), read = Stage.slices(input))
                }
                when (staged) {
                    is Stage.Outcome.Staged -> ShellEffectResult(
                        picked = ShellPicked(items = listOf(
                            ShellPickedItem(
                                stage_handle = staged.handle,
                                name = KitWords.DOC_SCAN_DEFAULT_FILENAME,
                                media_type = "application/pdf",
                                size = staged.handle.byte_size,
                            ),
                        )),
                    )
                    is Stage.Outcome.Refused -> scanStageFailure(staged)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: PdfWriteFailure) {
                scanFailure(failure.writeFailureReason(EffectReason.UNWRITABLE))
            } catch (_: Exception) {
                scanFailure(EffectReason.UNREADABLE)
            }
        }
    } catch (failure: IOException) {
        return scanFailure(failure.writeFailureReason(EffectReason.UNWRITABLE))
    } catch (_: OutOfMemoryError) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    } finally {
        photos.forEach { it.delete() }
        pdf.delete()
    }
}

/** One photo from the camera, staged as the camera wrote it and kept out of the phone's own library. */
internal suspend fun capturePhoto(
    context: Context,
    core: CentraidCore,
    temporary: Boolean = false,
    capture: suspend (Uri) -> Boolean,
): ShellEffectResult {
    val directory = ShareCopyCache.captures(context)
    val photo = runCatching {
        directory.mkdirs()
        File.createTempFile("photo-", ".jpg", directory)
    }.getOrNull() ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
    try {
        val taken = capture(FileProvider.getUriForFile(context, context.packageName + ".photocopies", photo))
        if (!taken || photo.length() == 0L) {
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
        }
        if (temporary) return withContext(Dispatchers.IO) { copyToRead(context, photo, photo.name, "image/jpeg") }
        val staged = withContext(Dispatchers.IO) {
            FileInputStream(photo).use { Stage.stage(core, "image/jpeg", photo.length(), read = Stage.slices(it)) }
        }
        return when (staged) {
            is Stage.Outcome.Staged -> ShellEffectResult(
                picked = ShellPicked(items = listOf(
                    ShellPickedItem(
                        stage_handle = staged.handle,
                        name = photo.name,
                        media_type = "image/jpeg",
                        size = staged.handle.byte_size,
                    ),
                )),
            )
            is Stage.Outcome.Refused -> scanStageFailure(staged)
        }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    } finally {
        photo.delete()
    }
}

/** [file] moved to where only the core reads it, and deletes it. */
private fun copyToRead(context: Context, file: File, name: String, mediaType: String): ShellEffectResult {
    val copy = FilesToRead.create(context)
    if (!file.renameTo(copy)) return scanFailure(EffectReason.UNWRITABLE)
    val item = ShellPickedItem(path = copy.path, name = name, media_type = mediaType, size = copy.length())
    return ShellEffectResult(picked = ShellPicked(items = listOf(item)))
}

private class PdfWriteFailure(cause: IOException) : IOException(cause)

private fun scanFailure(reason: String) = ShellEffectResult(failed = ShellFailed(reason = reason))

internal fun scanStageFailure(refusal: Stage.Outcome.Refused) =
    scanFailure(if (refusal.full) EffectReason.STORAGE_FULL else EffectReason.UNWRITABLE)

private fun cancelledScan() = ShellEffectResult(
    failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true),
)

private fun scanReview(photo: File): ScanReview {
    val source = renderOrientedPageBitmap(photo, 1_200_000L)
    return ScanReview(source, detectScanFrame(source))
}

internal fun createSinglePagePdf(photo: File, pdf: File) =
    createMultiPagePdf(listOf(photo), pdf)

/** Render each scanned camera image onto its own bounded PDF page, recycling each page bitmap immediately. */
internal fun createMultiPagePdf(photos: List<File>, pdf: File, edits: List<ScanFrame?>? = null) {
    require(edits == null || edits.size == photos.size)
    require(photos.isNotEmpty()) { "at least one page is required" }
    val document = PdfDocument()
    try {
        photos.forEachIndexed { index, photo ->
            val oriented = renderOrientedPageBitmap(photo, 4_000_000L)
            val page = try {
                val frame = if (edits == null) detectScanFrame(oriented) else edits[index]
                if (frame == null) oriented else cleanScanPage(oriented, frame).also { oriented.recycle() }
            } catch (failure: Throwable) {
                oriented.recycle()
                throw failure
            }
            try {
                writeBitmapPage(document, index + 1, page)
            } finally {
                page.recycle()
            }
        }
        try {
            FileOutputStream(pdf).use(document::writeTo)
        } catch (failure: IOException) {
            throw PdfWriteFailure(failure)
        }
    } finally {
        document.close()
    }
}

internal fun renderOrientedPageBitmap(photo: File, maxPixels: Long = MAX_DECODE_PIXELS): Bitmap {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(photo.absolutePath, bounds)
    require(bounds.outWidth > 0 && bounds.outHeight > 0) { "camera returned no image" }
    val sample = boundedDecodeSampleSize(bounds.outWidth, bounds.outHeight, maxPixels)
    val decoded = BitmapFactory.decodeFile(
        photo.absolutePath,
        BitmapFactory.Options().apply { inSampleSize = sample; inPreferredConfig = Bitmap.Config.ARGB_8888 },
    ) ?: error("camera image could not be decoded")
    return try {
        val orientation = ExifInterface(photo.absolutePath).getAttributeInt(
            ExifInterface.TAG_ORIENTATION,
            ExifInterface.ORIENTATION_NORMAL,
        )
        val matrix = matrixForExifOrientation(orientation)
        if (orientation == ExifInterface.ORIENTATION_NORMAL || orientation == ExifInterface.ORIENTATION_UNDEFINED) {
            decoded
        } else {
            Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, matrix, true).also {
                if (it !== decoded) decoded.recycle()
            }
        }
    } catch (failure: Throwable) {
        decoded.recycle()
        throw failure
    }
}

internal fun renderOrientedPageBitmap(
    resolver: android.content.ContentResolver,
    uri: Uri,
    maxPixels: Long = MAX_DECODE_PIXELS,
): Bitmap {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    requireNotNull(resolver.openInputStream(uri)) { "library photo is unavailable" }.use {
        BitmapFactory.decodeStream(it, null, bounds)
    }
    require(bounds.outWidth > 0 && bounds.outHeight > 0) { "library photo returned no image" }
    val sample = boundedDecodeSampleSize(bounds.outWidth, bounds.outHeight, maxPixels)
    val decoded = requireNotNull(resolver.openInputStream(uri)) { "library photo is unavailable" }.use {
        BitmapFactory.decodeStream(
            it,
            null,
            BitmapFactory.Options().apply { inSampleSize = sample; inPreferredConfig = Bitmap.Config.ARGB_8888 },
        )
    } ?: error("library photo could not be decoded")
    return try {
        val orientation = requireNotNull(resolver.openInputStream(uri)) { "library photo is unavailable" }.use {
            ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        }
        val matrix = matrixForExifOrientation(orientation)
        if (orientation == ExifInterface.ORIENTATION_NORMAL || orientation == ExifInterface.ORIENTATION_UNDEFINED) {
            decoded
        } else {
            Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, matrix, true).also {
                if (it !== decoded) decoded.recycle()
            }
        }
    } catch (failure: Throwable) {
        decoded.recycle()
        throw failure
    }
}

private fun writeBitmapPage(document: PdfDocument, pageNumber: Int, oriented: Bitmap) {
    val landscape = oriented.width > oriented.height
    val pageWidth = if (landscape) A4_LONG else A4_SHORT
    val pageHeight = if (landscape) A4_SHORT else A4_LONG
    val page = document.startPage(PdfDocument.PageInfo.Builder(pageWidth, pageHeight, pageNumber).create())
    val canvas = page.canvas
    canvas.drawColor(android.graphics.Color.WHITE)
    val availableWidth = pageWidth - PAGE_MARGIN * 2f
    val availableHeight = pageHeight - PAGE_MARGIN * 2f
    val scale = minOf(availableWidth / oriented.width, availableHeight / oriented.height)
    val width = oriented.width * scale
    val height = oriented.height * scale
    val left = (pageWidth - width) / 2f
    val top = (pageHeight - height) / 2f
    canvas.drawBitmap(oriented, null, android.graphics.RectF(left, top, left + width, top + height), null)
    document.finishPage(page)
}

internal fun boundedDecodeSampleSize(width: Int, height: Int, maxPixels: Long = MAX_DECODE_PIXELS): Int {
    require(width > 0 && height > 0)
    var sample = 1
    while ((width.toLong() / sample) * (height.toLong() / sample) > maxPixels) sample *= 2
    return sample
}

internal fun rotationForExifOrientation(orientation: Int): Int = when (orientation) {
    3 -> 180
    5, 6 -> 90
    7, 8 -> 270
    else -> 0
}

internal fun matrixForExifOrientation(orientation: Int): Matrix = Matrix().apply {
    val values = when (orientation) {
        2 -> floatArrayOf(-1f, 0f, 0f, 0f, 1f, 0f, 0f, 0f, 1f) // mirror horizontal
        3 -> floatArrayOf(-1f, 0f, 0f, 0f, -1f, 0f, 0f, 0f, 1f)
        4 -> floatArrayOf(1f, 0f, 0f, 0f, -1f, 0f, 0f, 0f, 1f) // mirror vertical
        5 -> floatArrayOf(0f, 1f, 0f, 1f, 0f, 0f, 0f, 0f, 1f) // transpose
        6 -> floatArrayOf(0f, -1f, 0f, 1f, 0f, 0f, 0f, 0f, 1f)
        7 -> floatArrayOf(0f, -1f, 0f, -1f, 0f, 0f, 0f, 0f, 1f) // transverse
        8 -> floatArrayOf(0f, 1f, 0f, -1f, 0f, 0f, 0f, 0f, 1f)
        else -> floatArrayOf(1f, 0f, 0f, 0f, 1f, 0f, 0f, 0f, 1f)
    }
    setValues(values)
}

private const val MAX_DECODE_PIXELS = 8_000_000L
private const val A4_SHORT = 595
private const val A4_LONG = 842
private const val PAGE_MARGIN = 24
