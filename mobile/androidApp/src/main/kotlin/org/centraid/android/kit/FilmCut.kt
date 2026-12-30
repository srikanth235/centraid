package org.centraid.android.kit

import android.content.Context
import android.media.MediaExtractor
import android.net.Uri

/** Where a video's frames can be copied as they are, with nothing that was cut left among them. */
internal object FilmCut {
    /** A copy may end this much earlier, never later. */
    const val GIVE_MS = 100L
    private const val AROUND = 64

    /** The last time at or just before [end] that no frame of before it needs a frame of after it, in decode order. */
    fun end(samples: List<Long>, end: Long): Long? {
        val near = samples.filter { it < end && it >= end - GIVE_MS }.sortedDescending()
        return (listOf(end) + near).firstOrNull { time ->
            val kept = samples.takeWhile { it < time }.size
            kept > 0 && samples.drop(kept).all { it >= time }
        }
    }

    /**
     * The start of the first packet of sound that still tells of the time after [end]: each packet also shapes the
     * one that follows it.
     */
    fun soundEnd(packets: List<Long>, end: Long): Long =
        packets.zipWithNext { packet, next -> packet to next + (next - packet) }.firstOrNull { it.second > end }?.first
            ?.coerceAtMost(end) ?: end

    /** Where a copy of the original may end so that nothing from after [endMs] stays in it; null when it must be encoded. */
    fun copiedEnd(context: Context, uri: Uri, endMs: Long, keepsSound: Boolean): Long? = withExtractor(context, uri) { film ->
        val kinds = (0 until film.trackCount).associateBy { film.getTrackFormat(it).mime().substringBefore('/') }
        val sound = kinds["audio"]?.takeIf { keepsSound }
        val last = if (sound == null) endMs else soundEnd(film.around(sound, endMs), endMs)
        val picture = kinds["video"] ?: return@withExtractor null
        end(film.around(picture, last), last)?.takeIf { it >= endMs - GIVE_MS }
    }

    /** How long after [startMs] the first packet of sound begins, in microseconds: one that began before it is left out. */
    fun soundDelayUs(context: Context, uri: Uri, startMs: Long): Long = withExtractor(context, uri) { film ->
        val sound = (0 until film.trackCount).firstOrNull { film.getTrackFormat(it).mime().startsWith("audio/") }
            ?: return@withExtractor 0
        film.selectTrack(sound)
        film.seekTo(startMs * 1000, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
        while (film.sampleTime in 0 until startMs * 1000) if (!film.advance()) break
        (film.sampleTime - startMs * 1000).coerceAtLeast(0)
    }

    /** The times of the samples from the full frame before [ms] to some way after it, as they are decoded. */
    private fun MediaExtractor.around(track: Int, ms: Long): List<Long> {
        selectTrack(track)
        seekTo((ms - GIVE_MS).coerceAtLeast(0) * 1000, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
        val times = mutableListOf<Long>()
        var after = 0
        while (sampleTime >= 0 && after < AROUND) {
            val time = Math.floorDiv(sampleTime, 1000L)
            times += time
            if (time >= ms) after += 1
            if (!advance()) break
        }
        unselectTrack(track)
        return times
    }
}
