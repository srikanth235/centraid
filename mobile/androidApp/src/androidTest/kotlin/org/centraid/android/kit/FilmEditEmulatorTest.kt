package org.centraid.android.kit

import android.content.ContentValues
import android.graphics.Bitmap
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import centraid.core.v1.RoomPhotoColours
import centraid.core.v1.RoomVideoCut
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellRenderEdit
import java.io.File
import kotlin.math.abs
import kotlin.math.pow
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import okio.ByteString.Companion.toByteString
import org.centraid.android.backup.LibraryRefs
import org.centraid.android.session.ShareCopyCache
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

private const val BEFORE = 500.0
private const val INSIDE = 1_500.0
private const val AFTER = 3_000.0

/** A leftover of a few milliseconds is louder than this; the edge of a tone that starts at once is not. */
private const val TRACE = 0.08

/** The new video, read from its file and not through a player. */
@RunWith(AndroidJUnit4::class)
class FilmEditEmulatorTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val folder = File(context.cacheDir, "films-${System.nanoTime()}").apply { mkdirs() }

    @After fun clean() {
        folder.deleteRecursively()
    }

    private fun film(name: String, start: Long, end: Long, turn: Int = 0): File = File(folder, name).also {
        FilmSample.write(
            it, frames = 120, turn = turn,
            tones = listOf(FilmSample.Tone(BEFORE, start), FilmSample.Tone(INSIDE, end), FilmSample.Tone(AFTER, 4_000)),
        )
    }

    private fun edit(file: File, start: Long, end: Long) = ShellRenderEdit(
        path = file.path, name = file.name, media_type = "video/mp4", crop_w_milli = 1000, crop_h_milli = 1000,
        colours = RoomPhotoColours(unchanged = true), copy_frames = true,
        cut = RoomVideoCut(start_ms = start, end_ms = end, keep_sound = true),
    )

    private fun saved(edit: ShellRenderEdit): File = File(folder, "saved-${System.nanoTime()}.mp4").also { target ->
        val answer = runBlocking {
            renderPhotoEdit(context, edit) { made, _, _ ->
                made.copyTo(target)
                ShellEffectResult(done = ShellDone())
            }
        }
        assertNull("${answer.failed}", answer.failed)
    }

    private fun checkNothingElseIsIn(file: File, frames: IntRange, give: Int = 0) {
        val bare = FilmSample.bared(file)
        val numbers = FilmSample.numbers(bare)
        assertEquals(numbers.sorted(), numbers)
        assertTrue("$numbers", numbers.all { it in frames })
        assertTrue("$numbers", numbers.toSet().size >= frames.count() - give)
        val levels = FilmSample.levels(bare)
        assertTrue(FilmSample.loudest(INSIDE, levels) > 0.7)
        assertTrue("before: ${FilmSample.loudest(BEFORE, levels)}", FilmSample.loudest(BEFORE, levels) < TRACE)
        assertTrue("after: ${FilmSample.loudest(AFTER, levels)}", FilmSample.loudest(AFTER, levels) < TRACE)
        val held = listOf("video", "audio").sumOf { kind -> FilmSample.packets(bare, kind).sumOf { it.bytes.size } }
        val boxes = FilmSample.boxes(file)
        assertEquals("only samples", held, boxes.filter { it.first == "mdat" }.sumOf { it.second.size })
        assertTrue("only empty room", boxes.filter { it.first == "free" }.all { box -> box.second.all { it == 0.toByte() } })
        assertEquals(boxes.map { it.first }.toString(), setOf("ftyp", "free", "moov", "mdat"), boxes.map { it.first }.toSet() + "free")
    }

    @Test fun aCutBetweenTwoFullFramesLeavesNothingOfWhatWasCut() {
        val original = film("beach.mp4", 1_250, 2_750)
        val kept = saved(edit(original, 1_250, 2_750))
        checkNothingElseIsIn(kept, 37..82, give = 3)
        val copied = FilmSample.packets(kept, "video").map { it.bytes.toList() }
        val own = FilmSample.packets(original, "video").map { it.bytes.toList() }
        assertTrue("the rest is copied", copied.takeLast(15).all { it in own })
    }

    @Test fun aCutLeavesNothingOfWhatWasCutWhenEveryFrameIsEncoded() {
        val original = film("rain.mp4", 1_100, 2_600)
        val turned = edit(original, 1_100, 2_600).copy(copy_frames = false)
        checkNothingElseIsIn(saved(turned), 33..78, give = 1)
    }

    @Test fun aCutAtAFullFrameCopiesEveryFrame() {
        val original = film("sea.mp4", 1_000, 2_750)
        val kept = saved(edit(original, 1_000, 2_750))
        checkNothingElseIsIn(kept, 30..82, give = 3)
        val copied = FilmSample.packets(kept, "video")
        val own = FilmSample.packets(original, "video").drop(30)
        copied.zip(own).forEach { (made, was) -> assertArrayEquals(was.bytes, made.bytes) }
    }

    @Test fun aMutedVideoKeepsItsFramesItsTurnAndItsDateAndNotItsPlace() {
        val original = film("quiet.mp4", 0, 4_000, turn = 90)
        val bytes = original.readBytes()
        val head = (0..bytes.size - 4).first { String(bytes, it, 4, Charsets.ISO_8859_1) == "mvhd" }
        val taken = 1_714_979_289L + 2_082_844_800L
        for (at in 0 until 4) bytes[head + 8 + at] = (taken shr (24 - at * 8)).toByte()
        original.writeBytes(bytes)
        val whole = edit(original, 0, 4_000)
        val kept = saved(whole.copy(cut = whole.cut!!.copy(keep_sound = false)))
        val copied = FilmSample.packets(kept, "video")
        val own = FilmSample.packets(original, "video")
        assertEquals(own.size, copied.size)
        copied.zip(own).forEach { (made, was) -> assertArrayEquals(was.bytes, made.bytes) }
        assertTrue(FilmSample.packets(kept, "audio").isEmpty())
        val told = MediaMetadataRetriever().apply { setDataSource(kept.path) }
        assertEquals("90", told.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION))
        assertTrue(told.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DATE).orEmpty().startsWith("20240506T0708"))
        assertNull(told.extractMetadata(MediaMetadataRetriever.METADATA_KEY_LOCATION))
        told.release()
        assertArrayEquals(bytes, original.readBytes())
    }

    @Test fun theSavedFramesAreTheOnesThePlanDraws() {
        val original = film("sun.mp4", 0, 4_000)
        val warm = RoomPhotoColours(
            matrix = listOf(4_300, 200, 0, 0, 40_000, 0, 3_900, 100, 0, 0, 150, 0, 3_300, 0, -30_000, 0, 0, 0, 4_096, 0),
            curve = ByteArray(256) { (255 * (it / 255.0).pow(0.85)).toInt().toByte() }.toByteString(),
        )
        val own = FilmSample.frames(original)
        for (colours in listOf(RoomPhotoColours(unchanged = true), warm)) {
            val asked = edit(original, 1_100, 2_600).copy(
                copy_frames = false, quarters = 1, flip_horizontal = true,
                crop_x_milli = 100, crop_y_milli = 200, crop_w_milli = 800, crop_h_milli = 500,
                out_width = 152, out_height = 160, colours = colours,
            )
            val kept = saved(asked)
            val upright = MediaMetadataRetriever().apply { setDataSource(kept.path) }
            val turn = upright.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION)!!.toInt()
            upright.release()
            val frames = FilmSample.frames(kept).map { PhotoTurn.upright(it, turn) }
            assertEquals(152 to 160, frames[0].width to frames[0].height)
            for ((frame, source) in listOf(1 to 34, 20 to 53, 40 to 73)) {
                val still = File(folder, "still.png")
                still.outputStream().use { own[source].compress(Bitmap.CompressFormat.PNG, 100, it) }
                val wanted = runBlocking { drawEdit(EditOriginal(context, Uri.fromFile(still)), asked) }
                val off = difference(wanted, frames[frame])
                assertTrue("frame $frame, unchanged ${colours.unchanged}: $off", off < 5)
            }
        }
    }

    private object PhotoTurn {
        fun upright(frame: Bitmap, turn: Int): Bitmap = if (turn == 0) frame else Bitmap.createBitmap(
            frame, 0, 0, frame.width, frame.height, android.graphics.Matrix().apply { postRotate(turn.toFloat()) }, false,
        )
    }

    /** The mean difference of a channel, in levels. */
    private fun difference(wanted: Bitmap, made: Bitmap): Double {
        assertEquals(wanted.width to wanted.height, made.width to made.height)
        var sum = 0L
        for (y in 0 until made.height) for (x in 0 until made.width) for (shift in listOf(0, 8, 16)) {
            sum += abs((wanted.getPixel(x, y) shr shift and 0xff) - (made.getPixel(x, y) shr shift and 0xff))
        }
        return sum / (made.width * made.height * 3.0)
    }

    @Test fun aStoppedOrFailedSaveLeavesNoFile() {
        val edits = ShareCopyCache.edits(context).apply { deleteRecursively() }
        val original = film("long.mp4", 0, 4_000)
        val stopped = runBlocking {
            val work = async {
                renderPhotoEdit(context, edit(original, 1_100, 2_600).copy(copy_frames = false, job_id = "film")) { _, _, _ ->
                    ShellEffectResult(done = ShellDone())
                }
            }
            PhotoEditJobs.writing.first { it }
            PhotoEditJobs.stop("film")
            work.await()
        }
        assertEquals(true, stopped.failed?.cancelled)
        assertTrue(edits.listFiles().orEmpty().isEmpty())
        val nothing = File(folder, "not-a-video.mp4").apply { writeText("not a video") }
        val failed = runBlocking { renderPhotoEdit(context, edit(nothing, 0, 1_000)) { _, _, _ -> error("nothing to keep") } }
        assertEquals(EffectReason.UNREADABLE, failed.failed?.reason)
        assertTrue(edits.listFiles().orEmpty().isEmpty())
    }

    @Test fun aVideoOnlyInThePhonesLibraryIsReadWhereItLies() {
        val made = film("library.mp4", 1_250, 2_750)
        val values = ContentValues().apply {
            put(MediaStore.Video.Media.DISPLAY_NAME, "film-${System.nanoTime()}.mp4")
            put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
        }
        val media = context.contentResolver
        val row = requireNotNull(media.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values))
        try {
            media.openOutputStream(row)!!.use { out -> made.inputStream().use { it.copyTo(out) } }
            val facts = requireNotNull(FilmFacts.read(context, row))
            assertEquals(PhotoSize(FilmSample.WIDTH, FilmSample.HEIGHT), facts.upright)
            assertTrue(isFilm(row.toString()))
            assertNotNull(filmFrame(media, row, 200))
            val asked = edit(made, 1_250, 2_750).copy(
                path = "", os_ref = LibraryRefs.of(true, android.content.ContentUris.parseId(row)),
            )
            checkNothingElseIsIn(saved(asked), 37..82, give = 3)
        } finally {
            media.delete(row, null, null)
        }
    }
}
