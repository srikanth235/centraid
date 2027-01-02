package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Rect
import android.net.Uri
import android.os.ParcelFileDescriptor
import androidx.test.core.app.ApplicationProvider
import centraid.core.v1.RoomPhotoColours
import centraid.core.v1.RoomPhotoDrawing
import centraid.core.v1.RoomPhotoMark
import centraid.core.v1.RoomPhotoStroke
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellRenderEdit
import java.io.File
import kotlin.math.abs
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import okio.ByteString.Companion.decodeHex
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** `contracts/photos/edit-render.json`: what both phones make of the same plans. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class PhotoEditContractTest {
    @get:Rule val folder = TemporaryFolder()

    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val contract = JSONObject(File("../../contracts/photos/edit-render.json").readText())

    private fun JSONArray.objects() = (0 until length()).map(::getJSONObject)
    private fun JSONArray.arrays() = (0 until length()).map(::getJSONArray)
    private fun JSONArray.ints() = (0 until length()).map(::getInt)
    private fun JSONArray.words() = (0 until length()).map(::getString)

    private fun JSONObject.pixels(): IntArray =
        getJSONArray("rows").words().flatMap { it.split(" ") }.map { 0xff000000.toInt() or it.toInt(16) }.toIntArray()

    private fun JSONObject.colours() = RoomPhotoColours(
        matrix = getJSONArray("matrix").arrays().flatMap { it.ints() },
        curve = getJSONArray("curve").words().joinToString("").decodeHex(),
        unchanged = getBoolean("unchanged"),
    )

    private fun file(pixels: IntArray, width: Int, height: Int): File = folder.newFile().also { made ->
        val bitmap = Bitmap.createBitmap(pixels, width, height, Bitmap.Config.ARGB_8888)
        made.outputStream().use { assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
    }

    /** The test runtime has no region decoder of its own. */
    private fun regions(held: ParcelFileDescriptor): PhotoRegions {
        val whole = BitmapFactory.decodeFileDescriptor(held.fileDescriptor)
        return object : PhotoRegions {
            override fun read(area: Rect, options: BitmapFactory.Options): Bitmap {
                val sample = options.inSampleSize
                val part = Bitmap.createBitmap(whole, area.left, area.top, area.width(), area.height())
                return Bitmap.createScaledBitmap(part, area.width() / sample, area.height() / sample, false)
                    .copy(Bitmap.Config.ARGB_8888, false)
            }
            override fun close() = whole.recycle()
        }
    }

    private fun drawn(photo: File, edit: ShellRenderEdit, atOnce: Int = 4_000_000): Bitmap =
        runBlocking { drawEdit(EditOriginal(context, Uri.fromFile(photo), ::regions), edit, atOnce) }

    private fun Bitmap.pixels() = IntArray(width * height).also { getPixels(it, 0, width, 0, 0, width, height) }

    @Test
    fun everyPlanGivesTheSharedPixels() {
        val picture = contract.getJSONObject("picture")
        val photo = file(picture.pixels(), picture.getInt("width"), picture.getInt("height"))
        val cases = contract.getJSONArray("cases").objects()
        assertTrue(cases.size >= 21)
        for (case in cases) {
            val plan = case.getJSONObject("plan")
            val expected = case.getJSONObject("expected")
            val edit = ShellRenderEdit(
                quarters = plan.getInt("quarters"),
                straighten = plan.getInt("straighten"),
                flip_horizontal = plan.getBoolean("flip_horizontal"),
                crop_x_milli = plan.getInt("crop_x_milli"),
                crop_y_milli = plan.getInt("crop_y_milli"),
                crop_w_milli = plan.getInt("crop_w_milli"),
                crop_h_milli = plan.getInt("crop_h_milli"),
                colours = plan.getJSONObject("colours").colours(),
            )
            for (atOnce in listOf(4_000_000, picture.getInt("width") * 2)) {
                val made = drawn(photo, edit, atOnce)
                assertEquals(case.getString("name"), expected.getInt("width") to expected.getInt("height"), made.width to made.height)
                assertArrayEquals(case.getString("name"), expected.pixels(), made.pixels())
            }
        }
    }

    @Test
    fun placesLandWhereTheCoreSaysWithinOnePixel() {
        for (item in contract.getJSONArray("geometry").objects()) {
            val (x, y, w, h) = item.getJSONArray("crop").ints()
            val plan = PhotoEditPlan(item.getInt("quarters"), item.getInt("straighten"), item.getBoolean("flip_horizontal"), x, y, w, h)
            val size = PhotoSize(item.getInt("width"), item.getInt("height"))
            val finished = plan.saved(size, video = false)
            val placed = plan.placement(size, finished)
            for (place in item.getJSONArray("places").arrays()) {
                fun part(at: Int) = (place.getDouble(at) / 10_000).toFloat()
                val landed = floatArrayOf(part(0) * size.width, part(1) * size.height).also(placed::mapPoints)
                assertEquals(part(2) * finished.width, landed[0], 1f)
                assertEquals(part(3) * finished.height, landed[1], 1f)
            }
        }
    }

    @Test
    fun savedSizesAreTheCores() {
        for (item in contract.getJSONArray("sizes").objects()) {
            val (x, y, w, h) = item.getJSONArray("crop").ints()
            val plan = PhotoEditPlan(quarters = item.getInt("quarters"), cropX = x, cropY = y, cropW = w, cropH = h)
            val made = plan.saved(PhotoSize(item.getInt("width"), item.getInt("height")), item.getBoolean("video"))
            assertEquals(item.getJSONArray("saved").ints(), listOf(made.width, made.height))
        }
    }

    @Test
    fun brightnessIsCountedTheSameWay() {
        val picture = contract.getJSONObject("picture")
        val bitmap = Bitmap.createBitmap(picture.pixels(), picture.getInt("width"), picture.getInt("height"), Bitmap.Config.ARGB_8888)
        val wanted = IntArray(256)
        contract.getJSONArray("brightness_counts").arrays().forEach { wanted[it.getInt(0)] = it.getInt(1) }
        assertEquals(wanted.asList(), PhotoColours.brightness(bitmap))
    }

    @Test
    fun linesCoverWhatTheCoreSaysTheyCover() {
        val drawing = contract.getJSONObject("drawing")
        val width = drawing.getInt("width")
        val height = drawing.getInt("height")
        val flat = 0xff000000.toInt() or drawing.getString("original").toInt(16)
        val marks = drawing.getJSONArray("marks").objects().map { mark ->
            RoomPhotoMark(
                rgb = mark.getString("rgb").toInt(16),
                opacity_percent = mark.getInt("opacity_percent"),
                stroke = RoomPhotoStroke(width = mark.getInt("width"), points = mark.getJSONArray("points").ints()),
            )
        }
        val made = drawn(
            file(IntArray(width * height) { flat }, width, height),
            ShellRenderEdit(
                crop_w_milli = 1000, crop_h_milli = 1000,
                colours = drawing.getJSONObject("colours").colours(), drawing = RoomPhotoDrawing(marks = marks),
            ),
        )
        val most = drawing.getInt("most_difference")
        for (sample in drawing.getJSONArray("samples").arrays()) {
            val got = made.getPixel(sample.getInt(0), sample.getInt(1))
            val wanted = sample.getString(2).toInt(16)
            for (shift in listOf(16, 8, 0)) {
                assertTrue("$sample", abs((got shr shift and 0xff) - (wanted shr shift and 0xff)) <= most)
            }
        }
    }

    @Test
    fun aStraightenedPhotoReadInPiecesHasNoSeamsAndNoEmptyCorners() {
        val width = 90
        val height = 70
        val photo = file(IntArray(width * height) { 0xff000000.toInt() or (it % width * 2 shl 16) or (it / width * 3 shl 8) or (it * 37 and 0x7f) }, width, height)
        val edit = ShellRenderEdit(quarters = 1, straighten = -9, flip_horizontal = true, crop_w_milli = 1000, crop_h_milli = 1000)
        val whole = drawn(photo, edit).pixels()
        val pieces = drawn(photo, edit, atOnce = width * 5).pixels()
        val apart = whole.indices.maxOf { at ->
            listOf(16, 8, 0).maxOf { abs((whole[at] shr it and 0xff) - (pieces[at] shr it and 0xff)) }
        }
        assertTrue("$apart", apart <= 2)
        assertTrue(whole.none { it == -1 })
    }

    @Test
    fun aPhotoOfFortyEightMegapixelsIsReadInPiecesAndTheOriginalIsLeftAlone() {
        val photo = folder.newFile("large.jpg")
        Bitmap.createBitmap(8_064, 6_048, Bitmap.Config.RGB_565).apply {
            eraseColor(0xff3380b2.toInt())
            photo.outputStream().use { assertTrue(compress(Bitmap.CompressFormat.JPEG, 90, it)) }
            recycle()
        }
        val before = photo.readBytes()
        val made = drawn(photo, ShellRenderEdit(quarters = 1, straighten = 4, crop_w_milli = 1000, crop_h_milli = 1000))
        assertEquals(4_242 to 5_656, made.width to made.height)
        for ((x, y) in listOf(0 to 0, 4_241 to 0, 0 to 5_655, 4_241 to 5_655, 2_000 to 2_828)) {
            val pixel = made.getPixel(x, y)
            assertTrue("$x, $y", abs((pixel shr 8 and 0xff) - 0x80) <= 3)
        }
        assertArrayEquals(before, photo.readBytes())
        assertTrue(BitmapFactory.Options().apply { inJustDecodeBounds = true; BitmapFactory.decodeFile(photo.path, this) }.outWidth == 8_064)
    }

    @Test
    fun aStoppedSaveAnswersThatItWasStopped() = runBlocking {
        val begun = CompletableDeferred<Unit>()
        val answer = async {
            PhotoEditJobs.run("job") {
                begun.complete(Unit)
                awaitCancellation()
            }
        }
        begun.await()
        PhotoEditJobs.stop("job")
        val made: ShellEffectResult = answer.await()
        assertEquals(EffectReason.CANCELLED, made.failed?.reason)
        assertEquals(true, made.failed?.cancelled)
    }
}
