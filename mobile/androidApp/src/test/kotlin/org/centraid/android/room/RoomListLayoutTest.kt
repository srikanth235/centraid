package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.unit.Density
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomPlace
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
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
class RoomListLayoutTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val taps = mutableListOf<String>()

    private fun show(key: String, vararg sections: RoomSection, fontScale: Float = 1f, anchor: String = "") {
        val room = Room(
            key = key,
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            ready = RoomReady(blocks = sections.map { RoomBlock(section = it) }),
            restore = anchor.takeIf(String::isNotEmpty)?.let { RoomPlace(anchor_selector_id = it) },
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
                    RoomView(room = room, onTap = taps::add, onChange = {})
                }
            }
        }
        rule.waitForIdle()
    }

    private fun docs(count: Int, next: String = ""): RoomSection {
        val cards = (0 until count).map { RoomDocCard(selector_id = "doc/$it", title = "Page $it") }
        return RoomSection(
            selector_id = "section/documents",
            blocks = listOf(RoomBlock(doc_cards = RoomDocCards(cards = cards))),
            next_page_selector_id = next,
        )
    }

    @Test
    fun documentLinesAreLazyAndOnlyAskForMoreAtTheLastLine() {
        show("docs", docs(50, next = "more"))
        rule.onNodeWithTag("doc/0").assertIsDisplayed().performClick()
        rule.onNodeWithTag("doc/49").assertDoesNotExist()
        assertEquals(listOf("doc/0"), taps)
        rule.onNodeWithTag("room-scroll-content").performScrollToIndex(17)
        rule.onNodeWithTag("doc/49").assertIsDisplayed()
        rule.runOnIdle { assertEquals(listOf("doc/0", "more"), taps) }
    }

    @Test
    fun largeTextDocumentLineIsCenteredWithoutAPaginationFoot() {
        show("docs", docs(4), fontScale = 1.5f)
        val card = rule.onNodeWithTag("doc/0").getUnclippedBoundsInRoot()
        val page = rule.onRoot().getUnclippedBoundsInRoot()
        assertEquals(card.left.value, (page.right - card.right).value, 0.6f)
        assertTrue(rule.onNodeWithTag("doc/1").getUnclippedBoundsInRoot().top > card.bottom)
    }

    @Test
    fun aPreviouslyLeadingDocumentRestoresInsideAThreeColumnLine() {
        show("docs", docs(60), anchor = "doc/47")
        rule.onNodeWithTag("doc/45").assertIsDisplayed()
        rule.onNodeWithTag("doc/47").assertIsDisplayed()
        rule.onNodeWithTag("doc/0").assertDoesNotExist()
    }

    @Test
    fun repeatedSelectorsInSeparateGroupsDoNotCollideOrLosePagination() {
        val row = RoomBlock(row = RoomRow(selector_id = "shared", title = "Shared"))
        val rows = (0 until 50).map { RoomBlock(row = RoomRow(selector_id = "row/$it", title = "Row $it")) }
        val first = RoomSection(selector_id = "first", blocks = listOf(row))
        val second = RoomSection(selector_id = "second", blocks = listOf(row) + rows, next_page_selector_id = "next")
        show("people", first, second)
        rule.onNodeWithTag("row/0").assertIsDisplayed()
        rule.onNodeWithTag("row/49").assertDoesNotExist()
        assertTrue(taps.isEmpty())
        rule.onNodeWithTag("room-scroll-content").performScrollToIndex(53)
        rule.onNodeWithTag("row/49").assertIsDisplayed()
        rule.runOnIdle { assertEquals(listOf("next"), taps) }
    }
}
