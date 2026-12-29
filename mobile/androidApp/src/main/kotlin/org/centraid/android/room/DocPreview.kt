package org.centraid.android.room

import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import centraid.core.v1.RoomThumb
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.effectAttempt
import org.centraid.android.kit.pdfPageCount
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

/** What a document's own bytes draw as: a picture file, or the first lines of its text. */
internal sealed interface DocPreview {
    data class Picture(val path: String, val pages: Int = 0) : DocPreview
    data class Lines(val text: String) : DocPreview
}

private const val PREVIEW_PDF_WIDTH = 480
private const val PREVIEW_TEXT_BYTES = 1024

/** The preview a [RoomThumb] names by `content_hash`, null while it loads or when it cannot be drawn (the glyph stays). */
@Composable
internal fun rememberDocPreview(thumb: RoomThumb?, countPages: Boolean = false): DocPreview? {
    if (thumb == null) return null
    if (thumb.text.isNotEmpty()) return DocPreview.Lines(thumb.text)
    val hash = thumb.content_hash.takeIf(String::isNotEmpty) ?: return null
    val type = thumb.media_type
    val resolver = LocalRoomPhotoContentResolver.current
    val context = LocalContext.current
    var preview by remember(hash, type, resolver, countPages) { mutableStateOf<DocPreview?>(null) }
    LaunchedEffect(hash, type, resolver, countPages) {
        preview = loadDocPreview(hash, type, { context.cacheDir }, countPages, resolver.documentFile)
    }
    return preview
}

internal suspend fun loadDocPreview(
    hash: String,
    type: String,
    cacheDir: () -> File,
    countPages: Boolean = false,
    resolve: suspend (String) -> String?,
): DocPreview? {
    val result = effectAttempt {
        val path = resolve(hash)
        if (path == null) null else withContext(Dispatchers.IO) {
            when {
                type.startsWith("image/") -> DocPreview.Picture(path)
                type == "application/pdf" -> firstPdfPage(File(path), File(cacheDir(), "doc-preview-$hash.png"), countPages)
                type.startsWith("text/") -> File(path).inputStream().use { input ->
                    val buffer = ByteArray(PREVIEW_TEXT_BYTES)
                    val read = input.read(buffer).coerceAtLeast(0)
                    DocPreview.Lines(String(buffer, 0, read, Charsets.UTF_8).lines().take(8).joinToString("\n"))
                }
                else -> null
            }
        }
    }
    currentCoroutineContext().ensureActive()
    return result.getOrNull()
}

private fun firstPdfPage(source: File, target: File, countPages: Boolean): DocPreview.Picture? {
    if (target.isFile) return DocPreview.Picture(target.absolutePath, if (countPages) pdfPageCount(source) else 0)
    return ParcelFileDescriptor.open(source, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
        PdfRenderer(fd).use { renderer ->
            if (renderer.pageCount == 0) return null
            renderer.openPage(0).use { page ->
                val scale = org.centraid.android.kit.pdfPageScale(page.width, page.height, PREVIEW_PDF_WIDTH)
                val bitmap = Bitmap.createBitmap(
                    (page.width * scale).toInt().coerceAtLeast(1),
                    (page.height * scale).toInt().coerceAtLeast(1),
                    Bitmap.Config.ARGB_8888,
                )
                bitmap.eraseColor(AndroidColor.WHITE)
                page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                target.outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
                DocPreview.Picture(target.absolutePath, if (countPages) renderer.pageCount else 0)
            }
        }
    }
}

/** A document's preview filling its frame: the page or picture, or the first lines of its text. */
@Composable
internal fun DocPreviewFill(preview: DocPreview, fit: Boolean = false) {
    when (preview) {
        is DocPreview.Picture -> ContentImage(path = preview.path, fit = fit, edged = fit)
        is DocPreview.Lines -> Box(Modifier.fillMaxSize().padding(10.dp)) {
            KitText(preview.text, KitType.Badge, Surface.body, maxLines = 8)
        }
    }
}
