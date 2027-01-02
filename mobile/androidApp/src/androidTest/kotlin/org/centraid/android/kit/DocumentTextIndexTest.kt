package org.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.pdf.PdfDocument
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import centraid.core.v1.DocumentTextFile
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DocumentTextIndexTest {
    @Test
    fun mixedPdfAndImageAreSearchableWithoutChangingTheOriginal() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val file = File.createTempFile("pages", ".blob", context.cacheDir)
        val picture = Bitmap.createBitmap(920, 640, Bitmap.Config.ARGB_8888)
        val ink = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK; textSize = 64f }
        val scan = DocumentTextFile(path = file.path)
        try {
            Canvas(picture).apply {
                drawColor(Color.WHITE)
                drawText("ORCHARD RECEIPT", 32f, 180f, ink)
            }
            file.outputStream().use { assertTrue(picture.compress(Bitmap.CompressFormat.PNG, 100, it)) }
            val words = requireNotNull(extractDocumentText(context, scan))
            assertTrue(words, words.contains("orchard", ignoreCase = true))
            PdfDocument().let { pdf ->
                repeat(3) { index ->
                    val page = pdf.startPage(PdfDocument.PageInfo.Builder(920, 640, index + 1).create())
                    if (index == 0) page.canvas.drawText("Pelican lighthouse", 32f, 180f, ink)
                    if (index == 2) page.canvas.drawBitmap(picture, 0f, 0f, null)
                    pdf.finishPage(page)
                }
                file.outputStream().use { pdf.writeTo(it) }
                pdf.close()
            }
            val original = file.readBytes()
            val task = scan.copy(pdf = true)
            val pages = requireNotNull(extractDocumentText(context, task)).split('\u000c')
            assertEquals(3, pages.size)
            assertTrue(pages[0], pages[0].contains("Pelican", ignoreCase = true))
            assertTrue(pages[2], pages[2].contains("orchard", ignoreCase = true))
            assertArrayEquals(original, file.readBytes())
            file.writeText("malformed")
            assertNull(extractDocumentText(context, task))
        } finally {
            file.delete()
            picture.recycle()
        }
    }
}
