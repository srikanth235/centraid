package dev.centraid.android.room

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
import dev.centraid.android.kit.ContentImage
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

/** What a document's own bytes draw as: a picture file, or the first lines of its text. */
internal sealed interface DocPreview {
    data class Picture(val path: String) : DocPreview
    data class Lines(val text: String) : DocPreview
}

private const val PREVIEW_PDF_WIDTH = 480
private const val PREVIEW_TEXT_BYTES = 1024

/** The preview a [RoomThumb] names by `content_hash`, null while it loads or when it cannot be drawn (the glyph stays). */
@Composable
internal fun rememberDocPreview(thumb: RoomThumb?): DocPreview? {
    val resolver = LocalRoomPhotoContentResolver.current
    val cache = LocalContext.current.cacheDir
    val hash = thumb?.content_hash.orEmpty()
    val type = thumb?.media_type.orEmpty()
    val lines = thumb?.text.orEmpty()
    if (lines.isNotEmpty()) return DocPreview.Lines(lines)
    var preview by remember(hash, type, resolver) { mutableStateOf<DocPreview?>(null) }
    LaunchedEffect(hash, type, resolver) {
        if (hash.isEmpty()) return@LaunchedEffect
        preview = loadDocPreview(hash, type, cache, resolver.documentFile)
    }
    return preview
}

internal suspend fun loadDocPreview(
    hash: String,
    type: String,
    cache: File,
    resolve: suspend (String) -> String?,
): DocPreview? {
    val result = try {
        val path = resolve(hash)
        if (path == null) null else withContext(Dispatchers.IO) {
            when {
                type.startsWith("image/") -> DocPreview.Picture(path)
                type == "application/pdf" -> firstPdfPage(File(path), File(cache, "doc-preview-$hash.png"))?.let(DocPreview::Picture)
                type.startsWith("text/") -> File(path).inputStream().use { input ->
                    val buffer = ByteArray(PREVIEW_TEXT_BYTES)
                    val read = input.read(buffer).coerceAtLeast(0)
                    DocPreview.Lines(String(buffer, 0, read, Charsets.UTF_8).lines().take(8).joinToString("\n"))
                }
                else -> null
            }
        }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        null
    }
    currentCoroutineContext().ensureActive()
    return result
}

private fun firstPdfPage(source: File, target: File): String? {
    if (target.isFile) return target.absolutePath
    return ParcelFileDescriptor.open(source, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
        PdfRenderer(fd).use { renderer ->
            if (renderer.pageCount == 0) return null
            renderer.openPage(0).use { page ->
                val height = PREVIEW_PDF_WIDTH * page.height / page.width.coerceAtLeast(1)
                val bitmap = Bitmap.createBitmap(PREVIEW_PDF_WIDTH, height.coerceAtLeast(1), Bitmap.Config.ARGB_8888)
                bitmap.eraseColor(AndroidColor.WHITE)
                page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                target.outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
                target.absolutePath
            }
        }
    }
}

/** A document's preview filling its frame: the page or picture, or the first lines of its text. */
@Composable
internal fun DocPreviewFill(preview: DocPreview, fit: Boolean = false) {
    when (preview) {
        is DocPreview.Picture -> ContentImage(path = preview.path, fit = fit)
        is DocPreview.Lines -> Box(Modifier.fillMaxSize().padding(10.dp)) {
            KitText(preview.text, KitType.Badge, Surface.body, maxLines = 8)
        }
    }
}
