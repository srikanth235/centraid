package org.centraid.android.room

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import org.centraid.android.kit.foldedWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PdfPageTest {
    private val paper = Size(400f, 600f)
    private val view = PdfView(Size(390f, 500f), 1f)

    @Test
    fun aPlaceOnThePageSurvivesTheWayToTheScreenAndBack() {
        val place = PdfSight().pinched(Offset(100f, 100f), Offset(100f, 100f), 2f, paper, view).place(paper, view)
        val back = place.page(place.screen(Offset(123f, 45f)))
        assertEquals(123f, back.x, 0.01f)
        assertEquals(45f, back.y, 0.01f)
        assertEquals(350f / 400f * 2f, place.scale, 0.001f)
    }

    @Test
    fun thePageStaysInViewHoweverFarItIsPushedOrEnlarged() {
        val far = PdfSight(zoom = 3f).moved(Offset(9000f, 9000f), paper, view).place(paper, view)
        assertEquals(Offset(20f, 12f), far.origin)
        val large = PdfSight().pinched(Offset.Zero, Offset.Zero, 50f, paper, view)
        assertEquals(PdfSight.NEAREST, large.zoom, 0f)
        val small = large.pinched(Offset.Zero, Offset.Zero, 0.001f, paper, view)
        assertEquals(1f, small.zoom, 0f)
        assertEquals(20f, small.place(paper, view).origin.x, 0.01f)
    }

    @Test
    fun aFieldBeingTypedInIsLargeEnoughToReadAndInView() {
        val field = Rect(40f, 560f, 160f, 574f)
        val place = PdfSight().showing(field, 9f, paper, view).place(paper, view)
        assertTrue(place.scale * 9f >= 15.9f)
        val shown = place.screen(field)
        assertTrue(shown.top >= 0f && shown.bottom <= view.size.height && shown.left >= 0f)
    }

    @Test
    fun wordsAreComparedWithCaseAccentsAndLineEndsAside() {
        val (letters, places) = foldedWords("The Café\r\n deposit ")
        assertEquals("the cafe deposit", letters)
        assertEquals(letters.length, places.size)
        assertEquals("The Café\r\n deposit ".indexOf('d'), places[letters.indexOf("deposit")])
    }

    @Test
    fun aPageDroppedWhereItStandsDoesNotMove() {
        val tiles = (0..2).map { PageBox(it, it * 100f, 0f, 90f, 140f) }
        assertNull(droppedPage(tiles, Offset(130f, 70f), from = 1, count = 3, rightToLeft = false))
        assertEquals(3, droppedPage(tiles, Offset(280f, 70f), from = 0, count = 3, rightToLeft = false))
        assertEquals(0, droppedPage(tiles, Offset(10f, 70f), from = 2, count = 3, rightToLeft = false))
    }
}
