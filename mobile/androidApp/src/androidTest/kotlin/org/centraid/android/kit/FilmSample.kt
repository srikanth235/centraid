package org.centraid.android.kit

import android.graphics.Bitmap
import android.media.Image
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt

/** A small video whose every frame says its own number and whose sound says which part it is of. */
internal object FilmSample {
    const val WIDTH = 320
    const val HEIGHT = 192
    private const val RATE = 30
    private const val SOUND_RATE = 48_000
    private const val COLUMNS = 8
    private const val LOUDNESS = 12_000
    private const val WAIT_US = 10_000L
    private val COLOURS = listOf(0xbe5a3c, 0x46aa50, 0x3c6ebe, 0x969696)

    data class Tone(val hertz: Double, val untilMs: Long)

    class Packet(val bytes: ByteArray, val timeUs: Long, val full: Boolean)

    private class Track(val format: MediaFormat, val packets: List<Packet>)

    /** A full frame each second. */
    fun write(target: File, frames: Int, tones: List<Tone>, turn: Int = 0) {
        val pictures = pictures(frames)
        val sounds = sounds(frames, tones)
        mux(target, turn, pictures, sounds)
        mux(target, turn, pictures, sounds.sooner(levels(target).indexOfFirst { abs(it) > 0.05 }))
    }

    /** An encoder of sound runs late and its file does not say so; the tones must lie where they are told to. */
    private fun Track.sooner(samples: Int): Track {
        val us = samples * 1_000_000L / SOUND_RATE
        return Track(format, packets.map { Packet(it.bytes, it.timeUs - us, it.full) }.filter { it.timeUs >= 0 })
    }

    private fun mux(target: File, turn: Int, pictures: Track, sounds: Track) {
        val muxer = MediaMuxer(target.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        muxer.setOrientationHint(turn)
        muxer.setLocation(48.85f, 2.35f)
        val tracks = listOf(pictures, sounds).map { muxer.addTrack(it.format) to it }
        muxer.start()
        for ((index, track) in tracks) for (packet in track.packets) {
            val info = MediaCodec.BufferInfo()
            info.set(0, packet.bytes.size, packet.timeUs, if (packet.full) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
            muxer.writeSampleData(index, ByteBuffer.wrap(packet.bytes), info)
        }
        muxer.stop()
        muxer.release()
    }

    private fun pictures(frames: Int): Track {
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, WIDTH, HEIGHT).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible)
            setInteger(MediaFormat.KEY_BIT_RATE, 4_000_000)
            setInteger(MediaFormat.KEY_FRAME_RATE, RATE)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
        }
        return encoded(format) { codec, index, turn ->
            if (turn == frames) return@encoded null
            draw(requireNotNull(codec.getInputImage(index)), turn)
            WIDTH * HEIGHT * 3 / 2 to turn * 1_000_000L / RATE
        }
    }

    /** The top half counts in black and white; the bottom half holds four colours. */
    private fun draw(image: Image, frame: Int) {
        val (lights, blues, reds) = image.planes.map { it }
        for (y in 0 until HEIGHT) for (x in 0 until WIDTH) {
            val counts = y < HEIGHT / 2
            val white = frame shr (x * COLUMNS / WIDTH) and 1 == 1
            val rgb = if (counts) (if (white) 0xebebeb else 0x141414) else COLOURS[x * COLOURS.size / WIDTH]
            val r = rgb shr 16 and 0xff
            val g = rgb shr 8 and 0xff
            val b = rgb and 0xff
            val light = (0.2126 * r + 0.7152 * g + 0.0722 * b)
            lights.buffer.put(y * lights.rowStride + x * lights.pixelStride, (16 + light * 219 / 255).roundToInt().toByte())
            if (y % 2 == 0 && x % 2 == 0) {
                val at = y / 2 * blues.rowStride + x / 2 * blues.pixelStride
                blues.buffer.put(at, (128 + (b - light) / 1.8556 * 224 / 255).roundToInt().toByte())
                reds.buffer.put(at, (128 + (r - light) / 1.5748 * 224 / 255).roundToInt().toByte())
            }
        }
    }

    private fun sounds(frames: Int, tones: List<Tone>): Track {
        val total = frames * SOUND_RATE / RATE
        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, SOUND_RATE, 1).apply {
            setInteger(MediaFormat.KEY_BIT_RATE, 96_000)
            setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
        }
        var said = 0
        return encoded(format) { codec, index, _ ->
            if (said >= total) return@encoded null
            val into = requireNotNull(codec.getInputBuffer(index)).order(ByteOrder.nativeOrder())
            into.clear()
            val count = min(into.remaining() / 2, total - said)
            val from = said
            repeat(count) { at ->
                val sample = from + at
                val tone = tones.firstOrNull { sample * 1_000L / SOUND_RATE < it.untilMs } ?: tones.last()
                into.putShort((LOUDNESS * sin(2 * PI * tone.hertz * sample / SOUND_RATE)).roundToInt().toShort())
            }
            said += count
            count * 2 to from * 1_000_000L / SOUND_RATE
        }
    }

    /** [feed] fills one input and answers its size and time, or null at the end. */
    private fun encoded(format: MediaFormat, feed: (MediaCodec, Int, Int) -> Pair<Int, Long>?): Track {
        val codec = MediaCodec.createEncoderByType(requireNotNull(format.getString(MediaFormat.KEY_MIME)))
        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        val packets = mutableListOf<Packet>()
        try {
            var turn = 0
            drain(codec, { index -> feed(codec, index, turn++) }) { buffer, info ->
                if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0) {
                    val bytes = ByteArray(info.size).also { buffer.position(info.offset); buffer.get(it) }
                    packets += Packet(bytes, info.presentationTimeUs, info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0)
                }
            }
            return Track(codec.outputFormat, packets)
        } finally {
            codec.release()
        }
    }

    private fun drain(codec: MediaCodec, feed: (Int) -> Pair<Int, Long>?, take: (ByteBuffer, MediaCodec.BufferInfo) -> Unit) =
        run(codec, feed) { index, info -> take(requireNotNull(codec.getOutputBuffer(index)), info) }

    private fun run(codec: MediaCodec, feed: (Int) -> Pair<Int, Long>?, take: (Int, MediaCodec.BufferInfo) -> Unit) {
        codec.start()
        val info = MediaCodec.BufferInfo()
        var fed = false
        while (true) {
            if (!fed) {
                val index = codec.dequeueInputBuffer(WAIT_US)
                if (index >= 0) {
                    val filled = feed(index)
                    fed = filled == null
                    codec.queueInputBuffer(
                        index, 0, filled?.first ?: 0, filled?.second ?: 0, if (fed) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0,
                    )
                }
            }
            val index = codec.dequeueOutputBuffer(info, WAIT_US)
            if (index < 0) continue
            if (info.size > 0) take(index, info)
            codec.releaseOutputBuffer(index, false)
            if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
        }
    }

    /** A copy of the file whose edit lists are blanked, so a reader is handed every sample the file holds. */
    fun bared(file: File): File {
        val bytes = file.readBytes()
        for (at in 0..bytes.size - 4) if (String(bytes, at, 4, Charsets.ISO_8859_1) == "edts") "free".toByteArray().copyInto(bytes, at)
        return File(file.parentFile, "bare-${file.name}").apply { writeBytes(bytes) }
    }

    /** The file's outermost boxes, by name. */
    fun boxes(file: File): List<Pair<String, ByteArray>> = buildList {
        val bytes = ByteBuffer.wrap(file.readBytes())
        while (bytes.remaining() >= 8) {
            val short = bytes.int.toLong() and 0xffffffffL
            val name = ByteArray(4).also { bytes.get(it) }
            val size = if (short == 1L) bytes.long - 16 else if (short == 0L) bytes.remaining().toLong() else short - 8
            add(String(name, Charsets.ISO_8859_1) to ByteArray(size.toInt()).also { bytes.get(it) })
        }
    }

    /** The samples as the file holds them, still encoded. */
    fun packets(file: File, kind: String): List<Packet> = opened(file, kind) { film, _ ->
        generateSequence {
            if (film.sampleTime < 0) return@generateSequence null
            val buffer = ByteBuffer.allocate(1 shl 20)
            val size = film.readSampleData(buffer, 0)
            val bytes = ByteArray(size).also { buffer.position(0); buffer.get(it) }
            Packet(bytes, film.sampleTime, film.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0).also { film.advance() }
        }.toList()
    }.orEmpty()

    private fun <T> opened(file: File, kind: String, work: (MediaExtractor, MediaFormat) -> T): T? {
        val film = MediaExtractor()
        try {
            film.setDataSource(file.path)
            val track = (0 until film.trackCount).firstOrNull { film.getTrackFormat(it).mime().startsWith("$kind/") } ?: return null
            film.selectTrack(track)
            return work(film, film.getTrackFormat(track))
        } finally {
            film.release()
        }
    }

    private fun decode(file: File, kind: String, take: (MediaCodec, Int, MediaCodec.BufferInfo) -> Unit) {
        opened(file, kind) { film, format ->
            if (kind == "video") {
                format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible)
                format.setInteger(MediaFormat.KEY_ROTATION, 0)
            }
            val codec = MediaCodec.createDecoderByType(format.mime())
            try {
                codec.configure(format, null, null, 0)
                run(codec, { index ->
                    val size = film.readSampleData(requireNotNull(codec.getInputBuffer(index)), 0)
                    if (size < 0) null else (size to film.sampleTime).also { film.advance() }
                }) { index, info -> take(codec, index, info) }
            } finally {
                codec.release()
            }
        }
    }

    /** Every frame as the file stores it, in the colours of BT.709. */
    fun frames(file: File): List<Bitmap> = buildList {
        decode(file, "video") { codec, index, _ -> codec.getOutputImage(index)?.use { add(it.bitmap()) } }
    }

    private fun Image.bitmap(): Bitmap {
        val (lights, blues, reds) = planes.map { it }
        val pixels = IntArray(cropRect.width() * cropRect.height())
        for (y in 0 until cropRect.height()) for (x in 0 until cropRect.width()) {
            val column = x + cropRect.left
            val row = y + cropRect.top
            val light = ((lights.buffer.get(row * lights.rowStride + column * lights.pixelStride).toInt() and 0xff) - 16) * 255.0 / 219
            val at = row / 2 * blues.rowStride + column / 2 * blues.pixelStride
            val blue = ((blues.buffer.get(at).toInt() and 0xff) - 128) * 255.0 / 224
            val red = ((reds.buffer.get(at).toInt() and 0xff) - 128) * 255.0 / 224
            fun level(value: Double) = value.roundToInt().coerceIn(0, 255)
            pixels[y * cropRect.width() + x] = 0xff000000.toInt() or
                (level(light + 1.5748 * red) shl 16) or
                (level(light - 0.1873 * blue - 0.4681 * red) shl 8) or
                level(light + 1.8556 * blue)
        }
        return Bitmap.createBitmap(pixels, cropRect.width(), cropRect.height(), Bitmap.Config.ARGB_8888)
    }

    /** The numbers the frames say of themselves. */
    fun numbers(file: File): List<Int> = frames(file).map { frame ->
        (0 until COLUMNS).sumOf { bit ->
            val seen = frame.getPixel(frame.width * (bit * 2 + 1) / (COLUMNS * 2), frame.height / 4)
            if (seen shr 8 and 0xff > 128) 1 shl bit else 0
        }
    }

    fun levels(file: File): DoubleArray {
        val levels = mutableListOf<Double>()
        decode(file, "audio") { codec, index, info ->
            val from = requireNotNull(codec.getOutputBuffer(index)).order(ByteOrder.nativeOrder())
            from.position(info.offset)
            repeat(info.size / 2) { levels += from.short.toDouble() / LOUDNESS }
        }
        return levels.toDoubleArray()
    }

    /** How loud a tone is at its loudest, as a share of the sample's own, over windows of 20 ms. */
    fun loudest(hertz: Double, levels: DoubleArray): Double {
        val window = SOUND_RATE / 50
        return (0..max(levels.size - window, 0) step window / 4).maxOf { first ->
            var across = 0.0
            var down = 0.0
            for (at in first until min(first + window, levels.size)) {
                val turn = 2 * PI * hertz * at / SOUND_RATE
                across += levels[at] * cos(turn)
                down += levels[at] * sin(turn)
            }
            sqrt(across * across + down * down) * 2 / window
        }
    }
}
