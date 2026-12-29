package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import centraid.core.v1.ShellPickedItem
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.tasks.await
import kotlinx.coroutines.withContext
import okio.ByteString.Companion.toByteString
import java.io.ByteArrayOutputStream

internal object AndroidOcrExtractor {
    private const val MAX_EDGE = 2048

    suspend fun prepare(context: Context, uri: Uri, name: String): ShellPickedItem? = withContext(Dispatchers.IO) {
        val bitmap = decode(context, uri) ?: return@withContext null
        val edge = maxOf(bitmap.width, bitmap.height)
        val preview = if (edge <= 448) bitmap else Bitmap.createScaledBitmap(
            bitmap, maxOf(1, bitmap.width * 448 / edge), maxOf(1, bitmap.height * 448 / edge), true,
        )
        val image = ByteArrayOutputStream()
        if (!preview.compress(Bitmap.CompressFormat.JPEG, 90, image)) return@withContext null
        ShellPickedItem(
            name = name, media_type = "image/jpeg", size = image.size().toLong(),
            chat_image = image.toByteArray().toByteString(), ocr_lines = recognize(bitmap),
        )
    }

    private suspend fun recognize(bitmap: Bitmap): List<String> =
        try {
            val recognizer = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
            val result = recognizer.process(InputImage.fromBitmap(bitmap, 0))
                .addOnCompleteListener { recognizer.close() }
                .await()
            result.textBlocks.flatMap { block ->
                block.lines.map { it.text.trim() }.filter(String::isNotEmpty)
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            emptyList()
        }

    internal fun decode(context: Context, uri: Uri): Bitmap? {
        val resolver = context.contentResolver
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            return ImageDecoder.decodeBitmap(ImageDecoder.createSource(resolver, uri)) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                val edge = maxOf(info.size.width, info.size.height)
                if (edge > MAX_EDGE) decoder.setTargetSize(
                    maxOf(1, (info.size.width.toLong() * MAX_EDGE / edge).toInt()),
                    maxOf(1, (info.size.height.toLong() * MAX_EDGE / edge).toInt()),
                )
            }
        }
        val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) }
        if (opts.outWidth <= 0 || opts.outHeight <= 0) return null
        opts.inSampleSize = 1
        while (maxOf(opts.outWidth, opts.outHeight) / opts.inSampleSize > MAX_EDGE) opts.inSampleSize *= 2
        opts.inJustDecodeBounds = false
        val bitmap = resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) } ?: return null
        val orientation = runCatching {
            resolver.openInputStream(uri)?.use {
                ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
            }
        }.getOrNull()
        val matrix = Matrix()
        when (orientation) {
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.setScale(-1f, 1f)
            ExifInterface.ORIENTATION_ROTATE_180 -> matrix.setRotate(180f)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> matrix.setScale(1f, -1f)
            ExifInterface.ORIENTATION_TRANSPOSE -> { matrix.setRotate(90f); matrix.postScale(-1f, 1f) }
            ExifInterface.ORIENTATION_ROTATE_90 -> matrix.setRotate(90f)
            ExifInterface.ORIENTATION_TRANSVERSE -> { matrix.setRotate(-90f); matrix.postScale(-1f, 1f) }
            ExifInterface.ORIENTATION_ROTATE_270 -> matrix.setRotate(-90f)
        }
        return if (matrix.isIdentity) bitmap else Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
    }
}
