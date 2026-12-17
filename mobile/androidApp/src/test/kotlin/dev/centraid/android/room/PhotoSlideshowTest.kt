package dev.centraid.android.room

import centraid.core.v1.RoomPhotoViewer
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PhotoSlideshowTest {
    @Test
    fun advancesOnTheSuppliedIntervalWrapsAndStopsWhenCancelled() = runTest {
        val pages = mutableListOf<Int>()
        val viewer = RoomPhotoViewer(count = 2, slideshow = true, slideshow_interval_ms = 750)
        val first = launch { viewer.runSlideshow(pages::add) }
        advanceTimeBy(749)
        assertEquals(emptyList<Int>(), pages)
        advanceTimeBy(2)
        assertEquals(listOf(1), pages)
        first.cancelAndJoin()
        val last = launch { viewer.copy(index = 1).runSlideshow(pages::add) }
        advanceTimeBy(751)
        last.cancelAndJoin()
        advanceTimeBy(1500)
        assertEquals(listOf(1, 0), pages)
    }

    @Test
    fun emptySinglePhotoAndManualViewersStayStill() = runTest {
        val pages = mutableListOf<Int>()
        RoomPhotoViewer(count = 0, slideshow = true, slideshow_interval_ms = 750).runSlideshow(pages::add)
        RoomPhotoViewer(count = 1, slideshow = true, slideshow_interval_ms = 750).runSlideshow(pages::add)
        RoomPhotoViewer(count = 2, slideshow_interval_ms = 750).runSlideshow(pages::add)
        RoomPhotoViewer(count = 2, slideshow = true).runSlideshow(pages::add)
        assertEquals(emptyList<Int>(), pages)
    }
}
