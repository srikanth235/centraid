package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoScrubbed
import centraid.core.v1.RoomPhotoScrubber
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoZoom
import centraid.core.v1.RoomReady
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class PhotoWindowGridTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val requests = mutableListOf<RoomPhotoScrubbed>()
    private var newer by mutableStateOf(0)
    private var zoom by mutableStateOf(RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL)

    @Test
    fun aLibraryThatFitsLeavesTheLastColumnTappable() {
        var opened = ""
        showLibrary(total = 8) { opened = it }
        rule.onNodeWithTag("photo-scrubber").assertDoesNotExist()
        rule.onNodeWithTag("tile/4").performTouchInput { click(Offset(width - 8f, center.y)) }
        rule.runOnIdle {
            assertEquals("tile/4", opened)
            assertTrue(requests.isEmpty())
        }
    }

    @Test
    fun aFullyLoadedLibraryStillHasAScrubberWhenItScrolls() {
        showLibrary(total = 100)
        rule.onNodeWithTag("photo-scrubber").assertIsDisplayed()
    }

    @Test
    fun aFarScrubShowsTheRequestedPhotoThenReachesBothEndsOfTheLibrary() {
        showLibrary()
        val bar = rule.onNodeWithTag("photo-scrubber")
        fun jump(fraction: Float, position: Int, responseStart: Int) {
            bar.performTouchInput { click(Offset(center.x, height * fraction)) }
            rule.runOnIdle {
                assertEquals(RoomPhotoScrubbed(position = position, windowed = true), requests.single())
                requests.clear()
                newer = responseStart
            }
            rule.onNodeWithTag("tile/${position - 1}").assertIsDisplayed()
        }

        rule.onNodeWithTag("tile/0").assertIsDisplayed()
        jump(0.5f, position = 2_076, responseStart = 1_972)
        rule.onNodeWithTag("tile/0").assertDoesNotExist()
        jump(0.001f, position = 4_151, responseStart = 3_952)
        jump(0.999f, position = 1, responseStart = 0)
        rule.runOnIdle { assertTrue(requests.isEmpty()) }
    }

    @Test
    fun releasingAtTheOldestPhotoUsesTheLiftPositionAfterAFastScrub() {
        showLibrary()
        rule.onNodeWithTag("photo-scrubber").performTouchInput {
            down(Offset(center.x, height * 0.9f))
            moveTo(center)
            updatePointerTo(0, Offset(center.x, 1f))
            up()
        }
        rule.runOnIdle {
            assertEquals(RoomPhotoScrubbed(position = 4_151, windowed = true), requests.last())
            newer = 3_952
        }
        rule.onNodeWithTag("tile/4150").assertIsDisplayed()
    }

    @Test
    fun pagingOlderAndNewerKeepsTheVisibleTileInPlace() {
        showLibrary()
        page(row = 39, photo = 156, responseStart = 72)
        page(row = 19, photo = 76, responseStart = 0)
    }

    @Test
    fun monthHeadingsAndAPartialMonthKeepTheVisiblePhotoWhenPaging() {
        zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS
        showLibrary()
        page(row = 36, photo = 150, responseStart = 72)
        page(row = 2, photo = 75, responseStart = 0)
    }

    @Test
    fun changingZoomKeepsTheSamePhotoVisibleAcrossUniformAndGroupedRows() {
        showLibrary()
        rule.onNodeWithTag("photo-grid-lazy-list").performScrollToIndex(25)
        val anchor = rule.onNodeWithTag("tile/100").assertIsDisplayed()
        rule.runOnIdle { zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS }
        anchor.assertIsDisplayed()
        rule.runOnIdle { zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS }
        anchor.assertIsDisplayed()
        rule.runOnIdle { zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL }
        anchor.assertIsDisplayed()
    }

    private fun page(row: Int, photo: Int, responseStart: Int) {
        rule.onNodeWithTag("photo-grid-lazy-list").performScrollToIndex(row)
        val tile = rule.onNodeWithTag("tile/$photo")
        val before = tile.assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        rule.runOnIdle {
            val request = requests.single()
            assertTrue(request.windowed)
            assertTrue(request.position - 1 in photo until photo + 40)
            requests.clear()
            newer = responseStart
        }
        assertEquals(before, tile.assertIsDisplayed().fetchSemanticsNode().boundsInRoot)
        rule.runOnIdle { assertTrue(requests.isEmpty()) }
    }

    private fun showLibrary(total: Int = 4_151, onTap: (String) -> Unit = {}) {
        rule.setContent {
            val end = minOf(newer + 200, total)
            val sections = (end - 1 downTo newer).groupBy { it / 25 }.map { (month, ids) ->
                RoomPhotoSection(
                    date = "Month $month",
                    heading = "Month $month",
                    tiles = ids.map { RoomPhotoTile(selector_id = "tile/$it") },
                )
            }
            val grid = RoomPhotoGrid(
                library = true,
                zoom = zoom,
                sections = sections,
                scrubber = RoomPhotoScrubber(total = total),
                newer_count = newer,
                next_page_selector_id = if (end < total) "more" else "",
            )
            val room = Room(
                key = "photos",
                kind = RoomKind.ROOM_KIND_APP_PLACE,
                ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = grid))),
            )
            CentraidTheme(dark = false) {
                RoomView(room, onTap = onTap, onChange = {}, onCanvas = { it.photo_scrub?.let(requests::add) })
            }
        }
    }
}
