package dev.centraid.android.kit

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import android.graphics.BitmapFactory
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * A PHOTOGRAPH FROM THE VAULT'S OWN FILE STORE (#1020, D-1020-DC1).
 *
 * The core answers a byte-door request with a PATH — a file inside this app's
 * own storage — rather than with bytes, so decoding and caching stay the
 * platform's and the core never buffers a photograph so a view can buffer it
 * again. This is the composable that opens one.
 *
 * **Decoded once per path while composed, off the UI thread.** A Compose body
 * recomposes freely, and a photo can be large; the bounded decoder runs on IO
 * and Compose keeps the bitmap for that path and size across recompositions.
 *
 * **A path that will not open draws nothing**, never a broken-image glyph: the
 * cell keeps its ground and the tile already says how many photographs there
 * are.
 */
@Composable
public fun ContentImage(path: String, maxDimension: Int = 2048) {
    val bitmap = key(path, maxDimension) {
        produceState<ImageBitmap?>(initialValue = null) {
            value = loadContentImage(path, maxDimension)
        }
    }
    if (bitmap.value != null) {
        Image(
            bitmap = checkNotNull(bitmap.value),
            // The mosaic is decoration over a count a screen reader already
            // reads ("19 photographs"); four unlabelled images announced one by
            // one would be four rows of nothing.
            contentDescription = null, // decorative
            modifier = Modifier.fillMaxSize(),
            // CROP AND FILL, never fit. A mosaic cell is a fixed rectangle and
            // a fitted photograph would letterbox inside it — four cells with
            // four different grounds read as a broken grid.
            contentScale = ContentScale.Crop,
        )
    }
}

internal suspend fun loadContentImage(
    path: String,
    maxDimension: Int = 2048,
    decode: (String) -> ImageBitmap? = { decodeBoundedContentImage(it, maxDimension) },
): ImageBitmap? = withContext(Dispatchers.IO) { runCatching { decode(path) }.getOrNull() }

internal fun contentImageSampleSize(width: Int, height: Int, maxDimension: Int = 2048): Int {
    if (width <= 0 || height <= 0 || maxDimension <= 0) return 1
    var sample = 1
    while (width / sample > maxDimension || height / sample > maxDimension) {
        sample *= 2
    }
    return sample
}

private fun decodeBoundedContentImage(path: String, maxDimension: Int): ImageBitmap? {
    val file = File(path)
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.absolutePath, bounds)
    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
    val sample = contentImageSampleSize(bounds.outWidth, bounds.outHeight, maxDimension)
    return BitmapFactory.decodeFile(
        file.absolutePath,
        BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = android.graphics.Bitmap.Config.ARGB_8888
        },
    )?.asImageBitmap()
}
