package dev.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.FileOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

// Robolectric has no PdfDocument: a page started there reports "document is closed".
@RunWith(AndroidJUnit4::class)
class ScanDocumentPdfEmulatorTest {
    @Test
    fun multiPagePdfPackagesMultipleCapturedPagesInOrder() {
        val dir = File(InstrumentationRegistry.getInstrumentation().targetContext.cacheDir, "scan-pdf-test")
        dir.deleteRecursively()
        check(dir.mkdirs())
        try {
            val pageOne = File(dir, "p1.jpg")
            val pageTwo = File(dir, "p2.jpg")
            val pdf = File(dir, "multi.pdf")
            writeTinyJpeg(pageOne, 120, 160, Color.RED)
            writeTinyJpeg(pageTwo, 200, 100, Color.BLUE)

            createMultiPagePdf(listOf(pageOne, pageTwo), pdf)

            assertTrue(pdf.length() > 0L)
            assertEquals("%PDF-", String(pdf.readBytes().copyOf(5), Charsets.US_ASCII))
            ParcelFileDescriptor.open(pdf, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
                PdfRenderer(fd).use { renderer ->
                    assertEquals(2, renderer.pageCount)
                    renderer.openPage(0).use { assertTrue("the portrait capture keeps a portrait page", it.height > it.width) }
                    renderer.openPage(1).use { assertTrue("the landscape capture gets a landscape page", it.width > it.height) }
                }
            }
        } finally {
            dir.deleteRecursively()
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
