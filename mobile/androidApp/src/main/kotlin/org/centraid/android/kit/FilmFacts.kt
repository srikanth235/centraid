package org.centraid.android.kit

import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.ColorInfo
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.transformer.EncoderUtil
import java.io.File
import java.io.IOException
import kotlin.math.max
import kotlin.math.roundToInt

private const val USUAL_FRAMES_A_SECOND = 30

/** What a video says of itself. */
internal data class FilmFacts(
    /** The pixels as they are looked at, the camera's own turn applied. */
    val upright: PhotoSize,
    val lengthMs: Long,
    val frameUs: Long,
    val highDynamicRange: Boolean,
    /** The phone has nothing that writes a high dynamic range. */
    val standardRangeOnly: Boolean,
    val silent: Boolean,
) {
    companion object {
        @OptIn(UnstableApi::class)
        private fun writes(picture: MediaFormat): Boolean {
            val colours = ColorInfo.Builder()
                .setColorSpace(C.COLOR_SPACE_BT2020)
                .setColorRange(C.COLOR_RANGE_LIMITED)
                .setColorTransfer(picture.number(MediaFormat.KEY_COLOR_TRANSFER))
                .build()
            return EncoderUtil.getSupportedEncodersForHdrEditing(MimeTypes.VIDEO_H265, colours).isNotEmpty()
        }

        fun read(context: Context, uri: Uri): FilmFacts? = reading {
            withExtractor(context, uri) { film ->
                val tracks = (0 until film.trackCount).map(film::getTrackFormat)
                val picture = tracks.firstOrNull { it.mime().startsWith("video/") } ?: return@withExtractor null
                val width = picture.number(MediaFormat.KEY_WIDTH)
                val height = picture.number(MediaFormat.KEY_HEIGHT)
                if (width <= 0 || height <= 0) return@withExtractor null
                val sideways = picture.number(MediaFormat.KEY_ROTATION) % 180 != 0
                val high = picture.number(MediaFormat.KEY_COLOR_TRANSFER) in
                    listOf(MediaFormat.COLOR_TRANSFER_ST2084, MediaFormat.COLOR_TRANSFER_HLG)
                val rate = picture.number(MediaFormat.KEY_FRAME_RATE).takeIf { it > 0 } ?: USUAL_FRAMES_A_SECOND
                FilmFacts(
                    upright = if (sideways) PhotoSize(height, width) else PhotoSize(width, height),
                    lengthMs = tracks.maxOf { if (it.containsKey(MediaFormat.KEY_DURATION)) it.getLong(MediaFormat.KEY_DURATION) else 0 } / 1000,
                    frameUs = 1_000_000L / rate,
                    highDynamicRange = high,
                    standardRangeOnly = high && !writes(picture),
                    silent = tracks.none { it.mime().startsWith("audio/") },
                )
            }
        }
    }
}

internal fun MediaFormat.mime(): String = getString(MediaFormat.KEY_MIME).orEmpty()

/** A whole number however the file holds it; 0 when it holds none. */
internal fun MediaFormat.number(key: String): Int = when {
    !containsKey(key) -> 0
    else -> runCatching { getInteger(key) }.getOrElse { runCatching { getFloat(key).roundToInt() }.getOrDefault(0) }
}

/** A video read where it lies: a file the vault holds, or a row of the phone's own library. */
internal fun filmUri(path: String): Uri =
    if (path.startsWith("content:") || path.startsWith("file:")) Uri.parse(path) else Uri.fromFile(File(path))

/** Whether a room's picture was answered with a video. */
internal fun isFilm(path: String): Boolean =
    path.startsWith("file:") || (path.startsWith("content:") && "/video/" in path)

internal fun <T> withExtractor(context: Context, uri: Uri, work: (MediaExtractor) -> T): T {
    val film = MediaExtractor()
    try {
        film.setDataSource(context, uri, null)
        return work(film)
    } finally {
        film.release()
    }
}

private inline fun <T> reading(work: () -> T?): T? = try {
    work()
} catch (_: IOException) {
    null
} catch (_: RuntimeException) {
    null
}

/** One upright frame near each of [timesUs], no longer than [edge]. */
internal fun filmFrames(context: Context, uri: Uri, timesUs: List<Long>, edge: Int): List<Bitmap> = reading {
    val film = MediaMetadataRetriever()
    try {
        film.setDataSource(context, uri)
        timesUs.mapNotNull { film.frame(it, edge) }
    } finally {
        film.release()
    }
}.orEmpty()

/** The first frame, for a photo's still tools. */
internal fun filmFrame(media: ContentResolver, uri: Uri, edge: Int): Bitmap? = reading {
    media.openFileDescriptor(uri, "r")?.use { held ->
        val film = MediaMetadataRetriever()
        try {
            film.setDataSource(held.fileDescriptor)
            film.frame(0, edge)
        } finally {
            film.release()
        }
    }
}

private fun MediaMetadataRetriever.frame(atUs: Long, edge: Int): Bitmap? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
        getScaledFrameAtTime(atUs, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, edge, edge)
    } else {
        getFrameAtTime(atUs, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)?.let { shrunk(it, edge) }
    }

private fun shrunk(frame: Bitmap, edge: Int): Bitmap {
    val scale = edge.toFloat() / max(frame.width, frame.height)
    if (scale >= 1f) return frame
    val small = Bitmap.createScaledBitmap(
        frame, max(1, (frame.width * scale).roundToInt()), max(1, (frame.height * scale).roundToInt()), true,
    )
    frame.recycle()
    return small
}
