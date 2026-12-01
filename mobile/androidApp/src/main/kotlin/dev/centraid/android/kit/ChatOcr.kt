package dev.centraid.android.kit

import android.graphics.BitmapFactory
import centraid.core.v1.AssistAttachment
import centraid.core.v1.AssistImageBytes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okio.ByteString.Companion.toByteString

/**
 * On-device OCR extractor for photo attachments sent to Chat.
 * Runs off the main thread and populates `AssistAttachment.ocr_lines` before sending a turn.
 */
internal fun interface OcrExtractor {
    suspend fun extractLines(imageBytes: ByteArray): List<String>
}

internal object AndroidOcrExtractor : OcrExtractor {
    @Volatile
    var delegate: OcrExtractor? = null

    override suspend fun extractLines(imageBytes: ByteArray): List<String> = withContext(Dispatchers.Default) {
        if (imageBytes.isEmpty()) return@withContext emptyList()
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(imageBytes, 0, imageBytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@withContext emptyList()
        delegate?.extractLines(imageBytes)
            ?.map(String::trim)
            ?.filter(String::isNotEmpty)
            .orEmpty()
    }
}

internal object ChatImageAttachments {
    suspend fun buildImageAttachment(
        imageBytes: ByteArray,
        mime: String,
        label: String,
        extractor: OcrExtractor = AndroidOcrExtractor,
    ): AssistAttachment {
        val lines = extractor.extractLines(imageBytes)
        return AssistAttachment(
            image_bytes = AssistImageBytes(
                content = imageBytes.toByteString(),
                mime = mime,
            ),
            label = label,
            ocr_lines = lines,
        )
    }
}
