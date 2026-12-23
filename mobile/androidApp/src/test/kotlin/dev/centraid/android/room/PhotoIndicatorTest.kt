package dev.centraid.android.room

import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoZoom
import org.junit.Test
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull

class PhotoIndicatorTest {
    @Test
    fun `a month heading is gone before it stands under the title and count`() {
        assertEquals(1f, PhotoIndicatorMath.headingAlpha(84f, 84f, 12f))
        assertEquals(0.5f, PhotoIndicatorMath.headingAlpha(78f, 84f, 12f))
        assertEquals(0f, PhotoIndicatorMath.headingAlpha(60f, 84f, 12f))
    }

    @Test
    fun aFingerAtTheFootStandsForTheNewestPhoto() {
        assertEquals(0, PhotoIndicatorMath.libraryIndex(0f, 100))
        assertEquals(99, PhotoIndicatorMath.libraryIndex(1f, 100))
        assertEquals(50, PhotoIndicatorMath.libraryIndex(0.5f, 100))
        assertEquals(0, PhotoIndicatorMath.libraryIndex(0.5f, 0))
    }

    @Test
    fun theThumbSpansTheLibraryNotTheLoadedPart() {
        val (top, height) = PhotoIndicatorMath.thumb(topFromOldest = 900, visible = 20, total = 1_000)
        assertEquals(0.9f, top, 0.001f)
        assertEquals(0.02f, height, 0.001f)
        val (clampedTop, _) = PhotoIndicatorMath.thumb(topFromOldest = 999, visible = 100, total = 1_000)
        assertEquals(0.9f, clampedTop, 0.001f)
    }

    @Test
    fun visiblePhotoOffsetsUseOnePrefixPassOverLayoutRows() {
        val counts = listOf(4, 0, 4, 2)
        val prefix = PhotoIndicatorMath.countPrefix(counts)
        assertEquals(listOf(0, 4, 4, 8, 10), prefix)
        assertEquals(8, prefix[3])
    }

    @Test
    fun aPlaceCountedFromTheNewestFindsItsRowOrIsNotLoadedYet() {
        val counts = listOf(4, 0, 4, 2)
        assertEquals(0, PhotoIndicatorMath.itemFor(3, counts))
        assertEquals(2, PhotoIndicatorMath.itemFor(4, counts))
        assertEquals(3, PhotoIndicatorMath.itemFor(9, counts))
        assertNull(PhotoIndicatorMath.itemFor(10, counts))
    }

    @Test
    fun aPinchStepsTheZoomLevelAndStopsAtTheEnds() {
        assertEquals(RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS, PhotoPinchMath.step(0.5f, RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL))
        assertEquals(RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS, PhotoPinchMath.step(0.5f, RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS))
        assertNull(PhotoPinchMath.step(0.5f, RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS))
        assertEquals(RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL, PhotoPinchMath.step(1.6f, RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS))
        assertNull(PhotoPinchMath.step(1.6f, RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL))
        assertNull(PhotoPinchMath.step(1.0f, RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS))
    }

    @Test
    fun allPacksTheLibraryAsOneRunOfFullRowsWithTheOldestPartialFirst() {
        val tiles = (0 until 45).map { RoomPhotoTile(selector_id = "tile/$it") }
        val rows = packFlowRows(tiles, 390f, 4, 2f, fillsFrom = 700f)
        assertEquals(12, rows.size)
        assertEquals(1, rows.first().tiles.size)
        assertEquals(11, rows.count { it.tiles.size == 4 })
        assertEquals("tile/0", rows.first().tiles.first().selector_id)
        val short = packFlowRows(tiles, 390f, 4, 2f, fillsFrom = 4000f)
        assertEquals("a library that does not fill the page starts with a full row", 4, short.first().tiles.size)
        assertEquals(1, short.last().tiles.size)
        assertEquals(4, packFlowRows(tiles, 390f, 4, 2f, fillsFrom = null).first().tiles.size)
    }
}
