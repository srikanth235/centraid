package org.centraid.android.kit

import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible

internal data class StoredPoster(val bitmap: ImageBitmap, val duration: String)

private const val POSTER_EDGE = 360
private val posterReads = Dispatchers.IO.limitedParallelism(1)

internal fun decodeStoredPoster(path: String): StoredPoster? = try {
    val video = MediaMetadataRetriever()
    try {
        video.setDataSource(path)
        val time = video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()
        val frame = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            video.getScaledFrameAtTime(-1, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, POSTER_EDGE, POSTER_EDGE)
        } else {
            val width = video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull() ?: 0
            val height = video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull() ?: 0
            if (width in 1..POSTER_EDGE && height in 1..POSTER_EDGE) video.frameAtTime else null
        }
        frame?.let {
            it.prepareToDraw()
            StoredPoster(it.asImageBitmap(), time?.takeIf { ms -> ms > 0 }?.let { ms -> MediaClock.clock(ms / 1000) }.orEmpty())
        }
    } finally {
        video.release()
    }
} catch (_: RuntimeException) {
    null
} catch (_: java.io.IOException) {
    null
}

@Composable
internal fun rememberStoredPoster(uri: String, beforeRead: suspend () -> Unit = {}): StoredPoster? {
    val scope = LocalContentImageCacheScope.current
    return key(scope, uri) {
        val cacheKey = if (scope.isEmpty()) null else "$scope\u0000poster\u0000$uri"
        produceState(initialValue = cacheKey?.let(contentImageCache::poster)) {
            if (value != null) return@produceState
            val path = Uri.parse(uri).path ?: return@produceState
            beforeRead()
            val frame = runInterruptible(posterReads) { decodeStoredPoster(path) } ?: return@produceState
            if (cacheKey != null) contentImageCache.put(cacheKey, frame.bitmap, frame.duration)
            value = frame
        }.value
    }
}

@Composable
internal fun PosterImage(poster: StoredPoster, modifier: Modifier = Modifier) {
    Image(bitmap = poster.bitmap, contentDescription = null, modifier = modifier.fillMaxSize(), contentScale = ContentScale.Crop)
}

@Composable
internal fun PhotoThumbnail(path: String) {
    if (path.startsWith("file://")) {
        rememberStoredPoster(path)?.let { PosterImage(it) }
    } else {
        ContentImage(path, maxDimension = TILE_IMAGE_MAX_DIMENSION)
    }
}
