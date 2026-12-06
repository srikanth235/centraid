package dev.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import java.io.File
import java.io.FileOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ScanDocumentCaptureTest {
    @get:Rule val temporary = TemporaryFolder()
    @Test
    fun largeCapturesAreDecodedWithinTheBitmapBudget() {
        assertEquals(2, boundedDecodeSampleSize(4_000, 3_000))
        assertEquals(8, boundedDecodeSampleSize(12_000, 12_000))
        assertThrows(IllegalArgumentException::class.java) { boundedDecodeSampleSize(0, 100) }
    }

    @Test
    fun cameraExifRotationIsAppliedToThePdfPage() {
        assertEquals(90, rotationForExifOrientation(6))
        assertEquals(180, rotationForExifOrientation(3))
        assertEquals(270, rotationForExifOrientation(8))
        assertEquals(0, rotationForExifOrientation(1))
    }

    @Test
    fun mirroredExifOrientationsAreAppliedInsteadOfDropped() {
        val horizontal = floatArrayOf(1f, 0f)
        matrixForExifOrientation(2).mapPoints(horizontal)
        assertEquals(-1f, horizontal[0], 0f)
        assertEquals(0f, horizontal[1], 0f)

        val vertical = floatArrayOf(0f, 1f)
        matrixForExifOrientation(4).mapPoints(vertical)
        assertEquals(0f, vertical[0], 0f)
        assertEquals(-1f, vertical[1], 0f)

        val transpose = floatArrayOf(1f, 0f)
        matrixForExifOrientation(5).mapPoints(transpose)
        assertEquals(0f, transpose[0], 0f)
        assertEquals(1f, transpose[1], 0f)
    }

    @Test
    fun multiPagePdfPackagesMultipleCapturedPagesInOrder() {
        val pageOne = File(temporary.root, "p1.jpg")
        val pageTwo = File(temporary.root, "p2.jpg")
        val pdf = File(temporary.root, "multi.pdf")
        writeTinyJpeg(pageOne, 120, 160, Color.RED)
        writeTinyJpeg(pageTwo, 200, 100, Color.BLUE)

        createMultiPagePdf(listOf(pageOne, pageTwo), pdf)

        assertTrue(pdf.length() > 0L)
        assertEquals("%PDF-", String(pdf.readBytes().copyOf(5), Charsets.US_ASCII))
        ParcelFileDescriptor.open(pdf, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
            PdfRenderer(fd).use { renderer ->
                assertEquals(2, renderer.pageCount)
            }
        }
    }

    private fun writeTinyJpeg(file: File, width: Int, height: Int, color: Int) {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        bitmap.eraseColor(color)
        try {
            FileOutputStream(file).use { out -> bitmap.compress(Bitmap.CompressFormat.JPEG, 90, out) }
        } finally {
            bitmap.recycle()
        }
    }
}
