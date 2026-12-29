package org.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import androidx.compose.ui.geometry.Offset
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.centraid.android.session.ShareCopyCache
import org.centraid.android.session.Stage
import org.centraid.core.CentraidCore
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class ScanPageTest {
    @Test
    fun detectsPerspectiveAndKeepsInkWithoutChangingTheCapture() {
        val source = Bitmap.createBitmap(800, 600, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(source)
        canvas.drawColor(Color.DKGRAY)
        val paper = Color.rgb(187, 187, 187)
        canvas.drawPath(Path().apply {
            moveTo(225f, 55f)
            lineTo(603f, 90f)
            lineTo(655f, 534f)
            lineTo(146f, 562f)
            close()
        }, Paint().apply { color = paper })
        canvas.drawRect(310f, 210f, 510f, 410f, Paint().apply { color = Color.BLACK })
        val frame = detectScanFrame(source)
        assertTrue(frame.valid())
        assertNotEquals(ScanFrame.full, frame)
        assertEquals(225f / 800, frame.corners.first().x, 0.01f)
        assertEquals(534f / 600, frame.corners[2].y, 0.01f)
        val page = cleanScanPage(source, frame)
        assertTrue(page.width in 495..520 && page.height in 500..525)
        assertTrue(Color.red(page.getPixel(30, 35)) > 228)
        assertTrue(Color.red(page.getPixel(page.width / 2, page.height / 2)) < 8)
        assertEquals(Color.DKGRAY, source.getPixel(0, 0))
        assertEquals(paper, source.getPixel(340, 120))
    }

    @Test
    fun lowContrastOrMissingPageKeepsTheWholePhoto() {
        val source = Bitmap.createBitmap(320, 480, Bitmap.Config.ARGB_8888)
        source.eraseColor(Color.WHITE)
        assertEquals(ScanFrame.full, detectScanFrame(source))
        Canvas(source).drawRect(18f, 25f, 280f, 423f, Paint().apply { color = Color.rgb(240, 240, 240) })
        assertEquals(ScanFrame.full, detectScanFrame(source))
        val clean = cleanScanPage(source, ScanFrame.full)
        assertEquals(320, clean.width)
        assertEquals(480, clean.height)
    }

    @Test
    fun backingOutDiscardsOnlyTheCurrentCornerDraft() {
        val review = ScanReview(Bitmap.createBitmap(64, 80, Bitmap.Config.ARGB_8888), ScanFrame.full)
        review.adjust()
        review.move(0, Offset(0.12f, 0.16f))
        assertNotEquals(review.frame.corners, review.corners)
        review.finishAdjusting(apply = false)
        assertEquals(ScanFrame.full.corners, review.corners)
        review.clean = false
        review.adjust()
        review.move(0, Offset(0.1f, 0.1f))
        review.finishAdjusting(apply = true)
        assertTrue(review.clean)
        assertEquals(Offset(0.1f, 0.1f), review.frame.corners.first())
        review.adjust()
        review.move(1, Offset(-0.05f, 0.05f))
        review.finishAdjusting(apply = false)
        assertEquals(review.frame.corners, review.corners)
        assertEquals(Offset(0.1f, 0.1f), review.frame.corners.first())
    }

    @Test
    fun invalidRetakeAndEmptyAdditionalPageKeepBothApprovedCaptures() = runBlocking {
        val context = RuntimeEnvironment.getApplication()
        val directory = ShareCopyCache.captures(context)
        val core = CentraidCore.answering(Dispatchers.Default) { error("Cancelled scans must not stage") }
        val first = Bitmap.createBitmap(64, 80, Bitmap.Config.ARGB_8888)
        val second = Bitmap.createBitmap(96, 120, Bitmap.Config.ARGB_8888)
        val crop = ScanFrame.full.moving(0, Offset(0.1f, 0.1f))
        var captures = 0
        val counts = mutableListOf<Int>()
        try {
            val empty = captureDocument(context, core, capture = { true }) { _, _ ->
                throw AssertionError("Empty scans cannot be reviewed")
            }
            assertEquals(EffectReason.UNREADABLE, empty.failed?.reason)
            val result = captureDocument(context, core, capture = { uri ->
                val file = directory.resolve(requireNotNull(uri.lastPathSegment))
                when (++captures) {
                    1, 2 -> file.outputStream().use {
                        assertTrue((if (captures == 1) first else second).compress(Bitmap.CompressFormat.JPEG, 95, it))
                    }
                    3 -> file.writeText("invalid image")
                }
                true
            }, askNextPage = { count, review ->
                counts.add(count)
                assertEquals(count, directory.listFiles().orEmpty().count { it.extension == "jpg" })
                when (captures) {
                    1 -> ScanNextAction.ADD_PAGE
                    2 -> {
                        review.frame = crop
                        ScanNextAction.RETAKE
                    }
                    else -> {
                        assertEquals(96, review.source.width)
                        assertEquals(crop, review.frame)
                        if (captures == 3) ScanNextAction.ADD_PAGE else ScanNextAction.CANCEL
                    }
                }
            })
            assertEquals(listOf(1, 2, 2, 2), counts)
            assertEquals(true, result.failed?.cancelled)
            assertTrue(directory.listFiles().isNullOrEmpty())
        } finally {
            core.close()
        }
    }

    @Test
    fun storageRefusalsDistinguishFullFromUnwritable() {
        assertEquals(EffectReason.STORAGE_FULL, scanStageFailure(Stage.Outcome.Refused("", full = true)).failed?.reason)
        assertEquals(EffectReason.UNWRITABLE, scanStageFailure(Stage.Outcome.Refused("")).failed?.reason)
    }

    @Test
    fun cornersCannotCrossOrLeaveTheImage() {
        val page = ScanFrame.full
        assertEquals(page, page.moving(0, Offset(0.94f, 0.91f)))
        assertEquals(page, page.moving(3, Offset(-0.11f, 1.4f)))
        assertNotEquals(page, page.moving(1, Offset(0.9f, 0.1f)))
    }
}
