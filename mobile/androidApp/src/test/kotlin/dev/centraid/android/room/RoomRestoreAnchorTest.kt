package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performScrollToIndex
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomPlace
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSearch
import centraid.core.v1.RoomSection
import dev.centraid.android.theme.CentraidTheme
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
class RoomRestoreAnchorTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun returningRoomRestoresTheCoreProvidedScrollAnchor() {
        val blocks = (0 until 40).map { index ->
            RoomBlock(row = RoomRow(selector_id = "row/$index", title = "Row $index"))
        }
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "people/detail",
            header_ = RoomHeader(title = "Person", back = RoomBack(label = "People", selector_id = "back")),
            restore = RoomPlace(anchor_selector_id = "row/39"),
            ready = RoomReady(blocks = blocks),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) }
        }
        rule.waitForIdle()

        rule.onNodeWithTag("row/39").assertIsDisplayed()
    }

    @Test
    fun returningSearchRestoresAndReportsAnchorsAcrossSearchRowsAndResults() {
        fun rows(key: String, count: Int) = (0 until count).map {
            RoomRow(selector_id = "$key/$it", title = "$key $it")
        }
        val recents = rows("recent", 10)
        val containers = rows("container", 3)
        val hits = rows("hit", 40).map { RoomBlock(row = it) }
        val section = RoomSection(selector_id = "hits", blocks = hits)
        val room = Room(
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            key = "notes",
            search = RoomSearch(open_ = true, selector_id = "search", recent = recents, containers = containers),
            restore = RoomPlace(anchor_selector_id = "hits", anchor_fraction_milli = 500),
            ready = RoomReady(blocks = listOf(RoomBlock(section = section))),
        )
        val reported = mutableListOf<Pair<String, Int>>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room, onTap = {}, onChange = {}, onScrolled = { id, fraction -> reported.add(id to fraction) })
            }
        }
        rule.onNodeWithTag("hit/20").assertIsDisplayed()
        rule.runOnIdle {
            assertEquals("hits", reported.last().first)
            assertTrue(reported.last().second in 499..500)
        }

        val list = rule.onNodeWithTag("room-scroll-content")
        list.performScrollToIndex(recents.size + 1)
        rule.runOnIdle { assertEquals("container/1", reported.last().first) }
        list.performScrollToIndex(5)
        rule.runOnIdle { assertEquals("recent/5", reported.last().first) }
    }
}
