package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomTrash
import centraid.core.v1.RoomTrashRow
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
class NextPageTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val failed = "Couldn’t load the rest. Try again."
    private val asked = mutableListOf<String>()

    private fun section(name: String, rows: Int, next: String, failed: String = "") = RoomBlock(
        section = RoomSection(
            selector_id = name,
            blocks = (0 until rows).map { RoomBlock(row = RoomRow(selector_id = "$name/$it", title = "$name $it")) },
            next_page_selector_id = next,
            next_page_failed = failed,
        ),
    )

    private fun show(blocks: () -> List<RoomBlock>) = rule.setContent {
        CentraidTheme(dark = false) {
            LazyColumn(Modifier.fillMaxSize().testTag("list")) {
                items(blocks()) { RoomBlockView(it, onTap = asked::add, onChange = {}) }
            }
        }
    }

    private fun scrollUntilAsked(count: Int) {
        repeat(60) {
            if (asked.size >= count) return
            rule.onNodeWithTag("list").performTouchInput { swipeUp(durationMillis = 400) }
            rule.waitForIdle()
        }
    }

    @Test
    fun aLongSectionAsksOnlyNearItsEndAndOnceForEachPage() {
        var blocks by mutableStateOf(listOf(section("a", 50, "a/more")))
        show { blocks }
        rule.waitForIdle()
        assertEquals("composed is not seen", emptyList<String>(), asked)

        scrollUntilAsked(1)
        assertEquals(listOf("a/more"), asked)
        repeat(3) { rule.onNodeWithTag("list").performTouchInput { swipeUp() } }
        rule.runOnIdle { blocks = listOf(section("a", 50, "a/more")) }
        rule.waitForIdle()
        assertEquals(listOf("a/more"), asked)

        rule.runOnIdle { blocks = listOf(section("a", 100, "a/more/1")) }
        rule.waitForIdle()
        assertEquals("the new rows are still ahead", listOf("a/more"), asked)
        scrollUntilAsked(2)
        assertEquals(listOf("a/more", "a/more/1"), asked)
    }

    @Test
    fun aShortPageGoesOnUntilTheScreenIsFull() {
        var blocks by mutableStateOf(listOf(section("a", 0, "a/more")))
        show { blocks }
        rule.waitForIdle()
        rule.runOnIdle { blocks = listOf(section("a", 0, "a/more/1")) }
        rule.waitForIdle()
        rule.runOnIdle { blocks = listOf(section("a", 60, "a/more/2")) }
        rule.waitForIdle()
        assertEquals(listOf("a/more", "a/more/1"), asked)
    }

    @Test
    fun eachSectionOnAPageAsksForItsOwn() {
        show { listOf(section("a", 40, "a/more"), section("b", 40, "b/more")) }
        scrollUntilAsked(1)
        assertEquals(listOf("a/more"), asked)
        scrollUntilAsked(2)
        assertEquals(listOf("a/more", "b/more"), asked)
    }

    @Test
    fun aFailedPageWaitsForATap() {
        show { listOf(section("a", 2, "a/more", failed)) }
        rule.onNodeWithText(failed).assertIsDisplayed()
        rule.waitForIdle()
        assertEquals(emptyList<String>(), asked)
        rule.onNodeWithTag("a/more").performClick()
        assertEquals(listOf("a/more"), asked)
    }

    @Test
    fun trashAsksNearItsEnd() {
        val rows = (0 until 40).map { RoomTrashRow(selector_id = "trash/$it", title = "Item $it") }
        show { listOf(RoomBlock(trash = RoomTrash(rows = rows, next_page_selector_id = "trash/more"))) }
        rule.waitForIdle()
        assertEquals(emptyList<String>(), asked)
        scrollUntilAsked(1)
        assertEquals(listOf("trash/more"), asked)
    }

    @Test
    fun anAlbumGridAsksNearItsEndAndShowsNoButton() {
        fun grid(tiles: Int, next: String, failed: String = "") = RoomPhotoGrid(
            sections = listOf(RoomPhotoSection(tiles = (0 until tiles).map { RoomPhotoTile(selector_id = "tile/$it") })),
            next_page_selector_id = next,
            next_page_failed = failed,
        )
        var shown by mutableStateOf(grid(150, "grid/more"))
        rule.setContent {
            CentraidTheme(dark = false) { PhotoGridCanvas(grid = shown, onTap = asked::add, onChange = {}, onCanvas = {}) }
        }
        rule.waitForIdle()
        assertEquals(emptyList<String>(), asked)
        rule.onNodeWithTag("photo-grid-lazy-list").performScrollToIndex(45)
        rule.waitForIdle()
        assertEquals(listOf("grid/more"), asked)
        rule.runOnIdle { shown = grid(150, "grid/more", failed) }
        rule.onNodeWithTag("photo-grid-lazy-list").performScrollToIndex(50)
        rule.onNodeWithTag("grid/more").performClick()
        assertEquals(listOf("grid/more", "grid/more"), asked)
    }

    @Test
    fun nearIsOnTheScreenOrWithinHalfOfOne() {
        assertTrue(nearsScreen(0f, 1000))
        assertTrue(nearsScreen(1500f, 1000))
        assertFalse(nearsScreen(1501f, 1000))
        assertFalse(nearsScreen(-501f, 1000))
        assertFalse(nearsScreen(0f, 0))
    }
}
