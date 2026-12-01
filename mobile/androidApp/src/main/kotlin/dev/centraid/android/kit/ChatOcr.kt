package dev.centraid.android.kit

import android.graphics.BitmapFactory
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** A picked photo's text, read on the phone for Chat (`ShellPickedItem.ocr_lines`): nothing leaves the phone. */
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
