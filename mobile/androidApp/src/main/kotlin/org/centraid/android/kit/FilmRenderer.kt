@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package org.centraid.android.kit

import android.content.Context
import android.net.Uri
import android.system.ErrnoException
import android.system.OsConstants
import androidx.media3.common.Effect
import androidx.media3.common.MediaItem
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.container.Mp4LocationData
import androidx.media3.transformer.Codec
import androidx.media3.transformer.Composition
import androidx.media3.transformer.DefaultEncoderFactory
import androidx.media3.transformer.EditedMediaItem
import androidx.media3.transformer.EditedMediaItemSequence
import androidx.media3.transformer.Effects
import androidx.media3.transformer.ExportException
import androidx.media3.transformer.ExportResult
import androidx.media3.transformer.InAppMp4Muxer
import androidx.media3.transformer.ProgressHolder
import androidx.media3.transformer.Transformer
import androidx.media3.transformer.VideoEncoderSettings
import centraid.core.v1.ShellRenderEdit
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.ByteBuffer
import kotlin.math.min
import kotlin.math.roundToLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val PROGRESS_TICK_MS = 250L
private const val LEAST_BIT_RATE = 1_000_000L

internal class FilmFull : IOException("no room for the new video")

/** The kept part of an original, in milliseconds. */
private class Kept(val start: Long, val end: Long, val length: Long, val sound: Boolean) {
    val whole: Boolean get() = start == 0L && end == length
}

/**
 * Writes the new video beside the original. Its frames are copied when nothing that was cut would stay among them,
 * all but the ones before the first full frame, and encoded once when it would, or when they change.
 */
internal suspend fun renderFilm(context: Context, original: Uri, edit: ShellRenderEdit, target: File, progress: (Int) -> Unit): ExportResult {
    val (facts, bytes) = withContext(Dispatchers.IO) {
        FilmFacts.read(context, original) to (context.contentResolver.openFileDescriptor(original, "r")?.use { it.statSize } ?: 0)
    }
    if (facts == null) throw FileNotFoundException("not a video")
    val end = edit.cut?.end_ms?.takeIf { it > 0 } ?: facts.lengthMs
    val kept = Kept(
        start = min(edit.cut?.start_ms ?: 0, facts.lengthMs),
        end = min(end, facts.lengthMs),
        length = facts.lengthMs,
        sound = edit.cut?.keep_sound != false && !facts.silent,
    )
    if (kept.start >= kept.end) throw FileNotFoundException("nothing kept")
    val share = (kept.end - kept.start).toDouble() / facts.lengthMs
    if (target.absoluteFile.parentFile!!.usableSpace < bytes * share * 2 + LEAST_ROOM) throw FilmFull()
    val copiedEnd = if (!edit.copy_frames) null else if (kept.end == kept.length) kept.end else withContext(Dispatchers.IO) {
        FilmCut.copiedEnd(context, original, kept.end, kept.sound)
    }
    val composition = if (copiedEnd != null && copiedEnd > kept.start) {
        composition(original, Kept(kept.start, copiedEnd, kept.length, kept.sound), Effects.EMPTY, edit)
    } else {
        val sounds = if (!kept.sound || kept.whole) emptyList() else {
            val delay = withContext(Dispatchers.IO) { FilmCut.soundDelayUs(context, original, kept.start) }
            listOf(FilmSound((kept.end - kept.start) * 1000, delay))
        }
        composition(original, kept, Effects(sounds, edit.pictures(facts)), edit)
    }
    val bitRate = (bytes * 8_000.0 / facts.lengthMs).roundToLong().coerceIn(LEAST_BIT_RATE, Int.MAX_VALUE.toLong())
    return withContext(Dispatchers.Main) { export(context, composition, target, bitRate.toInt(), progress) }
}

private fun composition(original: Uri, kept: Kept, effects: Effects, edit: ShellRenderEdit): Composition {
    val item = MediaItem.Builder().setUri(original)
    if (!kept.whole) {
        val clip = MediaItem.ClippingConfiguration.Builder().setStartPositionMs(kept.start)
        if (kept.end < kept.length) clip.setEndPositionMs(kept.end)
        item.setClippingConfiguration(clip.build())
    }
    val film = EditedMediaItem.Builder(item.build()).setRemoveAudio(!kept.sound).setEffects(effects).build()
    val sequence = if (kept.sound) {
        EditedMediaItemSequence.withAudioAndVideoFrom(listOf(film))
    } else {
        EditedMediaItemSequence.withVideoFrom(listOf(film))
    }
    return Composition.Builder(sequence)
        .setHdrMode(if (edit.standard_range) Composition.HDR_MODE_TONE_MAP_HDR_TO_SDR_USING_OPEN_GL else Composition.HDR_MODE_KEEP_HDR)
        .build()
}

private fun ShellRenderEdit.pictures(facts: FilmFacts): List<Effect> {
    val plan = PhotoEditPlan.of(this)
    val finished = if (out_width > 0 && out_height > 0) PhotoSize(out_width, out_height) else plan.saved(facts.upright, video = true)
    val colours = PhotoColours.of(colours)
    return listOfNotNull(FilmPlacement(plan, finished), FilmColours(colours).takeUnless { colours.unchanged })
}

/** Runs on the main thread, where the export says how far it is; the work itself is on threads of its own. */
private suspend fun export(context: Context, composition: Composition, target: File, bitRate: Int, progress: (Int) -> Unit): ExportResult {
    val done = CompletableDeferred<ExportResult>()
    val transformer = Transformer.Builder(context)
        .experimentalSetTrimOptimizationEnabled(true)
        .setMuxerFactory(InAppMp4Muxer.Factory { entries -> entries.removeAll { it is Mp4LocationData } })
        .setEncoderFactory(FilmEncoders(context, bitRate))
        .addListener(object : Transformer.Listener {
            override fun onCompleted(composition: Composition, exportResult: ExportResult) {
                done.complete(exportResult)
            }

            override fun onError(composition: Composition, exportResult: ExportResult, exportException: ExportException) {
                done.completeExceptionally(exportException.asFailure())
            }
        })
        .build()
    return kotlinx.coroutines.coroutineScope {
        transformer.start(composition, target.absolutePath)
        val watch = launch {
            val holder = ProgressHolder()
            while (true) {
                if (transformer.getProgress(holder) == Transformer.PROGRESS_STATE_AVAILABLE) progress(holder.progress * 10)
                delay(PROGRESS_TICK_MS)
            }
        }
        try {
            done.await()
        } finally {
            watch.cancel()
            if (!done.isCompleted) transformer.cancel()
        }
    }
}

/** Whatever is encoded is as fine as the original. Asked for by itself, a bit rate would have every frame encoded. */
private class FilmEncoders(context: Context, bitRate: Int) : Codec.EncoderFactory by DefaultEncoderFactory.Builder(context)
    .setRequestedVideoEncoderSettings(VideoEncoderSettings.Builder().setBitrate(bitRate).build())
    .build() {
    override fun videoNeedsEncoding(): Boolean = false
}

private fun ExportException.asFailure(): Exception {
    val causes = generateSequence<Throwable>(this) { it.cause }.take(8)
    return when {
        causes.any { it is ErrnoException && it.errno == OsConstants.ENOSPC || "ENOSPC" in it.message.orEmpty() } -> FilmFull()
        errorCode == ExportException.ERROR_CODE_IO_FILE_NOT_FOUND || errorCode == ExportException.ERROR_CODE_IO_NO_PERMISSION ->
            FileNotFoundException("no original")
        else -> this
    }
}

/** Has the sound encoded again and lets none from after the picture's end in. It starts [delayUs] after the picture. */
private class FilmSound(private val lengthUs: Long, private val delayUs: Long) : BaseAudioProcessor() {
    private var silent = 0
    private var left = 0L

    private fun bytes(us: Long): Long = us * inputAudioFormat.sampleRate / 1_000_000 * inputAudioFormat.bytesPerFrame

    override fun onConfigure(inputAudioFormat: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat = inputAudioFormat

    override fun onFlush(streamMetadata: AudioProcessor.StreamMetadata) {
        silent = bytes(min(delayUs, lengthUs)).toInt()
        left = bytes(lengthUs) - silent
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val taken = min(left, inputBuffer.remaining().toLong()).toInt()
        left -= taken
        val kept = inputBuffer.duplicate().order(inputBuffer.order())
        kept.limit(kept.position() + taken)
        val made = replaceOutputBuffer(silent + taken)
        repeat(silent) { made.put(0) }
        silent = 0
        made.put(kept).flip()
        inputBuffer.position(inputBuffer.limit())
    }
}
