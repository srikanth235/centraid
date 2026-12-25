package org.centraid.android.kit

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DocumentPreviewTest {
    @Test
    fun theMediaTypeChoosesPagesAPictureOrTheNameAlone() {
        assertEquals(PreviewKind.PDF, previewKind("application/pdf"))
        assertEquals(PreviewKind.PDF, previewKind("Application/PDF; charset=binary"))
        assertEquals(PreviewKind.IMAGE, previewKind("image/jpeg"))
        assertEquals(PreviewKind.OTHER, previewKind("application/vnd.openxmlformats-officedocument.wordprocessingml.document"))
        assertEquals(PreviewKind.OTHER, previewKind(""))
    }

    @Test
    fun anImageIsSampledDownOnlyWhileItStillCoversTheFittedBox() {
        assertEquals(4, fitSampleSize(4000, 3000, 1000, 2000))
        assertEquals(2, fitSampleSize(3000, 4000, 1080, 1600))
        assertEquals(1, fitSampleSize(800, 600, 1080, 1600))
        assertEquals(1, fitSampleSize(0, 600, 1080, 1600))
    }

    @Test
    fun aPageIsDrawnAtTheScreensWidthAndATallPageStaysBounded() {
        assertEquals(1080f / 612f, pdfPageScale(612, 792, 1080), 0.0001f)
        assertEquals(4096f / 20000f, pdfPageScale(612, 20000, 1080), 0.0001f)
        assertEquals(1f, pdfPageScale(0, 792, 1080), 0f)
    }

    @Test
    fun aShortTextIsWhole() {
        val file = File.createTempFile("short", ".txt").apply { writeText("Café\nbread"); deleteOnExit() }
        assertEquals("Café\nbread" to false, readWrittenText(file, 1024))
    }

    @Test
    fun anEmptyTextFileReadsAsEmpty() {
        val file = File.createTempFile("empty", ".txt").apply { deleteOnExit() }
        assertEquals("" to false, readWrittenText(file, 1024))
    }

    @Test
    fun aLongTextIsCutOnACharacterAndSaysSo() {
        val file = File.createTempFile("long", ".txt").apply { writeText("é".repeat(100)); deleteOnExit() }
        val (text, cut) = readWrittenText(file, 101)
        assertTrue(cut)
        assertEquals(50, text.length)
        assertFalse(text.contains('\uFFFD'))
    }
}
