package org.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File

/** The PDFs a page is drawing from, each opened once. A renderer draws one page at a time, so readers take turns. */
internal class PdfFiles {
    private val turn = Mutex()
    private val open = HashMap<String, PdfRenderer>()
    private val images = object : android.util.LruCache<String, Bitmap>(48 shl 20) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.allocationByteCount
    }
    private var words: PdfWordFiles? = null
    private var closed = false

    /** Page [page], from 1, on white, its longest side [longest] pixels. */
    suspend fun image(path: String, page: Int, longest: Int): ImageBitmap? {
        val key = "$page\u0000$longest\u0000$path"
        images.get(key)?.let { return it.asImageBitmap() }
        val bitmap = read(path, page) { it.onWhite(longest.toFloat() / maxOf(it.width, it.height)) } ?: return null
        images.put(key, bitmap)
        return bitmap.asImageBitmap()
    }

    suspend fun <T> read(path: String, page: Int, use: (PdfRenderer.Page) -> T?): T? = withContext(Dispatchers.IO) {
        turn.withLock {
            if (closed) return@withLock null
            runCatching {
                val pdf = open.getOrPut(path) {
                    PdfRenderer(ParcelFileDescriptor.open(File(path), ParcelFileDescriptor.MODE_READ_ONLY))
                }
                if (page in 1..pdf.pageCount) pdf.openPage(page - 1).use(use) else null
            }.getOrNull()
        }
    }

    /** What [use] finds among the words of a page; null where this phone cannot say. */
    suspend fun <T> words(path: String, page: Int, use: (PdfPageWords) -> T?): T? = withContext(Dispatchers.IO) {
        turn.withLock {
            if (closed || !searchesPdfPages()) return@withLock null
            runCatching { (words ?: PdfWordFiles().also { words = it }).read(path, page, use) }.getOrNull()
        }
    }

    fun close() {
        CoroutineScope(Dispatchers.IO).launch {
            turn.withLock {
                closed = true
                open.values.forEach { runCatching { it.close() } }
                open.clear()
                if (searchesPdfPages()) words?.close()
                images.evictAll()
            }
        }
    }
}

@Composable
internal fun rememberPdfFiles(): PdfFiles {
    val files = remember { PdfFiles() }
    DisposableEffect(files) { onDispose { files.close() } }
    return files
}
