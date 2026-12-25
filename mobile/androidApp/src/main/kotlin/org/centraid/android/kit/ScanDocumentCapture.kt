package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.graphics.pdf.PdfDocument
import android.media.ExifInterface
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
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
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal enum class ScanNextAction {
    ADD_PAGE,
    FINISH,
    CANCEL,
}

internal const val MAX_SCAN_PAGES: Int = 32

internal class ScanNextPageDoor {
    private class Asking(val pageCount: Int, val choice: CompletableDeferred<ScanNextAction>)

    private var current by mutableStateOf<Asking?>(null)

    suspend fun ask(pageCount: Int): ScanNextAction {
        val next = Asking(pageCount, CompletableDeferred())
        current?.choice?.complete(ScanNextAction.CANCEL)
        current = next
        return try {
            next.choice.await()
        } finally {
            if (current === next) current = null
        }
    }

    @Composable
    fun Host() {
        val asking = current ?: return
        val answer = { action: ScanNextAction -> asking.choice.complete(action); Unit }
        Dialog(onDismissRequest = { answer(ScanNextAction.FINISH) }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .background(Surface.sheetCard)
                    .padding(20.dp)
                    .testTag("scan-next-page-dialog"),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                KitText(
                    text = "${KitWords.PHOTO_KIND_SCAN} (${asking.pageCount})",
                    rung = KitType.Section,
                    color = Surface.ink,
                )
                InkButton(
                    label = KitWords.SAVE,
                    testTag = "scan-finish-pdf",
                    onPress = { answer(ScanNextAction.FINISH) },
                )
                OutlineButton(
                    label = KitWords.NEXT,
                    testTag = "scan-add-page",
                    onPress = { answer(ScanNextAction.ADD_PAGE) },
                )
                OutlineButton(
                    label = KitWords.CANCEL,
                    ink = "destructive",
                    testTag = "scan-cancel",
                    onPress = { answer(ScanNextAction.CANCEL) },
                )
            }
        }
    }
}

/** Capture one or more camera images, package them as a multi-page PDF, then hand bytes to core-owned staging. */
internal suspend fun captureDocument(
    context: Context,
    core: CentraidCore,
    capture: suspend (Uri) -> Boolean,
    askNextPage: suspend (pageCount: Int) -> ScanNextAction = { ScanNextAction.FINISH },
): ShellEffectResult {
    val directory = ShareCopyCache.captures(context)
    if (!directory.exists() && !directory.mkdirs()) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
    }
    val photos = mutableListOf<File>()
    val pdf = runCatching { File.createTempFile("scan-doc-", ".pdf", directory) }.getOrNull()
        ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
    try {
        while (photos.size < MAX_SCAN_PAGES) {
            val photo = runCatching { File.createTempFile("scan-page-", ".jpg", directory) }.getOrNull()
                ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
            photos.add(photo)
            val photoUri = FileProvider.getUriForFile(context, context.packageName + ".photocopies", photo)
            if (!capture(photoUri)) {
                photos.removeAt(photos.lastIndex).delete()
                if (photos.isEmpty()) {
                    return ShellEffectResult(
                        failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true),
                    )
                }
                break
            }
            if (photos.size >= MAX_SCAN_PAGES) break
            when (askNextPage(photos.size)) {
                ScanNextAction.ADD_PAGE -> continue
                ScanNextAction.FINISH -> break
                ScanNextAction.CANCEL -> return ShellEffectResult(
                    failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true),
                )
            }
        }
        return withContext(Dispatchers.IO) {
            try {
                createMultiPagePdf(photos, pdf)
                val staged = FileInputStream(pdf).use { input ->
                    Stage.stage(core, "application/pdf", pdf.length()) { max ->
                        val bytes = ByteArray(max)
                        val count = input.read(bytes)
                        if (count <= 0) ByteArray(0) else bytes.copyOf(count)
                    }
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
            }
        }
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
            is Stage.Outcome.Refused -> ShellEffectResult(
                failed = ShellFailed(reason = if (staged.full) EffectReason.STORAGE_FULL else EffectReason.UNWRITABLE),
            )
        }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    } finally {
        photo.delete()
    }
}

/** Decode a bounded camera bitmap and write an honest one-page PDF without auto-cropping. */
internal fun createSinglePagePdf(photo: File, pdf: File) =
    createMultiPagePdf(listOf(photo), pdf)

/** Render each scanned camera image onto its own bounded PDF page, recycling each page bitmap immediately. */
internal fun createMultiPagePdf(photos: List<File>, pdf: File) {
    require(photos.isNotEmpty()) { "at least one page is required" }
    val document = PdfDocument()
    try {
        photos.forEachIndexed { index, photo ->
            val oriented = renderOrientedPageBitmap(photo)
            try {
                writeBitmapPage(document, index + 1, oriented)
            } finally {
                oriented.recycle()
            }
        }
        FileOutputStream(pdf).use(document::writeTo)
    } finally {
        document.close()
    }
}

internal fun renderOrientedPageBitmap(photo: File, maxPixels: Long = MAX_DECODE_PIXELS.toLong()): Bitmap {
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
    maxPixels: Long = MAX_DECODE_PIXELS.toLong(),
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

internal fun boundedDecodeSampleSize(width: Int, height: Int, maxPixels: Long = MAX_DECODE_PIXELS.toLong()): Int {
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
