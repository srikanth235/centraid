package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import centraid.core.v1.DocumentTextFile
import centraid.core.v1.DocumentTextRequest
import centraid.core.v1.DocumentTextResponse
import centraid.core.v1.DocumentTextResult
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.tasks.await
import kotlinx.coroutines.withContext
import org.centraid.core.CentraidCore
import org.centraid.core.CoreOutcome

internal class DocumentTextIndex(private val context: Context, private val core: CentraidCore) {
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private val vaultEpoch = MutableStateFlow(0L)

    fun refresh(vaultChanged: Boolean) {
        if (vaultChanged) vaultEpoch.value++ else wake.trySend(Unit)
    }

    suspend fun run(foreground: StateFlow<Boolean>) {
        combine(foreground, vaultEpoch) { visible, epoch -> if (visible) epoch else null }
            .collectLatest { epoch ->
                if (epoch == null) return@collectLatest
                wake.trySend(Unit)
                for (signal in wake) {
                    delay(700)
                    wake.tryReceive()
                    backfill()
                }
            }
    }

    private suspend fun ask(request: DocumentTextRequest): DocumentTextResponse? {
        currentCoroutineContext().ensureActive()
        val outcome = core.call(Envelope(request_id = 0, request = Request(document_text = request)))
        return when (outcome) {
            is CoreOutcome.Answered -> outcome.value.response?.document_text
            is CoreOutcome.Failed -> null
        }
    }

    private suspend fun backfill() {
        var owner = ""
        var cursor = 0L
        do {
            val page = ask(DocumentTextRequest(owner_vault_id = owner, before_row = cursor)) ?: return
            if (page.owner_vault_id.isEmpty()) return
            owner = page.owner_vault_id
            for (file in page.files) {
                currentCoroutineContext().ensureActive()
                val text = extractDocumentText(context, file) ?: continue
                val result = DocumentTextResult(content_id = file.content_id, text = text)
                if (ask(DocumentTextRequest(owner_vault_id = owner, result = result))?.owner_vault_id != owner) return
            }
            cursor = page.next_before_row
            if (cursor > 0) delay(20)
        } while (cursor > 0)
    }
}

private const val MAX_UNITS = 240_000
private const val MAX_PAGES = 512

internal suspend fun extractDocumentText(context: Context, file: DocumentTextFile): String? {
    val recognizer = lazy { TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS) }
    suspend fun readImage(bitmap: Bitmap): String {
        try {
            currentCoroutineContext().ensureActive()
            // ML Kit borrows the bitmap until the task finishes, even on cancellation.
            return withContext(NonCancellable) {
                recognizer.value.process(InputImage.fromBitmap(bitmap, 0)).await().text
            }
        } finally {
            bitmap.recycle()
        }
    }
    return try {
        val source = File(file.path)
        val words = StringBuilder()
        if (file.pdf) {
            ParcelFileDescriptor.open(source, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
                PdfRenderer(fd).use { pdf ->
                    if (pdf.pageCount == 0) return null
                    for (index in 0 until minOf(pdf.pageCount, MAX_PAGES)) {
                        currentCoroutineContext().ensureActive()
                        if (words.length >= MAX_UNITS) break
                        if (index > 0) words.append('\u000c')
                        pdf.openPage(index).use { page ->
                            val layer = if (Build.VERSION.SDK_INT >= 35) {
                                runCatching {
                                    page.textContents.joinToString("\n") { it.text }
                                }.getOrNull()
                            } else null
                            val text = layer?.takeIf { it.isNotBlank() } ?:
                                readImage(page.onWhite(2048f / maxOf(page.width, page.height)))
                            words.appendPage(text)
                        }
                    }
                }
            }
        } else {
            val image = AndroidOcrExtractor.decode(context, Uri.fromFile(source)) ?: return null
            words.appendPage(readImage(image))
        }
        words.toString()
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        null
    } finally {
        if (recognizer.isInitialized()) recognizer.value.close()
    }
}

private fun StringBuilder.appendPage(value: String) {
    val end = minOf(value.length, MAX_UNITS - length)
    for (index in 0 until end) {
        val char = value[index]
        if (index == end - 1 && char.isHighSurrogate()) break
        append(if (char == '\u000c' || char == '\u0000') ' ' else char)
    }
}
