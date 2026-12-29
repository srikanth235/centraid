package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomPdfPageTile
import centraid.core.v1.RoomPdfPages
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomSectionStyle
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RowDragTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val changes = mutableListOf<RoomChange>()

    private fun show(block: RoomBlock) = rule.setContent {
        CentraidTheme { RoomBlockView(block, onTap = {}, onChange = { changes += it }) }
    }

    private fun rows(style: RoomSectionStyle = RoomSectionStyle.ROOM_SECTION_STYLE_UNSPECIFIED) = RoomBlock(
        section = RoomSection(
            style = style,
            blocks = listOf("one", "two", "three").map { id ->
                RoomBlock(
                    row = RoomRow(
                        selector_id = "row/$id",
                        title = id,
                        informational = true,
                        move_selector_id = "row/$id/move",
                        move_grip = true,
                        menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(RoomMenuItem(selector_id = "row/$id/down", label = "Move down"))))),
                    ),
                )
            },
        ),
    )

    private fun SemanticsNodeInteraction.drag(hold: Boolean, from: Rect.() -> Offset, by: Rect.() -> Offset) {
        val box = fetchSemanticsNode().boundsInRoot
        rule.mainClock.autoAdvance = false
        rule.onRoot().performTouchInput { down(box.from()) }
        if (hold) rule.mainClock.advanceTimeBy(1000)
        repeat(20) {
            rule.onRoot().performTouchInput { moveBy(box.by() / 20f) }
            rule.mainClock.advanceTimeByFrame()
        }
        rule.onRoot().performTouchInput { up() }
        rule.mainClock.advanceTimeByFrame()
        rule.mainClock.autoAdvance = true
        rule.waitForIdle()
    }

    private fun moved() = changes.map { it.selector_id to it.option }

    @Test
    fun aRowInACardFollowsItsTwoLinesAtOnce() {
        show(rows(RoomSectionStyle.ROOM_SECTION_STYLE_CARD))
        rule.onNodeWithText("one", useUnmergedTree = true)
            .drag(hold = false, from = { centerLeft - Offset(40f, 0f) }, by = { Offset(0f, 160f) })
        assertEquals(listOf("row/one/move" to "row/three"), moved())
    }

    @Test
    fun aHeldRowIsDraggedFromAnywhere() {
        show(rows())
        rule.onNodeWithText("one", useUnmergedTree = true)
            .drag(hold = true, from = { center }, by = { Offset(0f, 160f) })
        assertEquals(listOf("row/one/move" to "row/three"), moved())
    }

    @Test
    fun aRowHeldWhereItIsOpensItsMenu() {
        show(rows())
        rule.onNodeWithText("one", useUnmergedTree = true).drag(hold = true, from = { center }, by = { Offset.Zero })
        assertEquals(emptyList<Pair<String, String>>(), moved())
        rule.onNodeWithText("Move down").assertIsDisplayed()
    }

    @Test
    fun aHeldPageIsDraggedToAnotherPlace() {
        show(
            RoomBlock(
                pdf_pages = RoomPdfPages(
                    pages = (1..6).map { RoomPdfPageTile(selector_id = "page/$it", label = "$it", move_selector_id = "page/$it/move") },
                ),
            ),
        )
        rule.onNodeWithTag("page/1").drag(hold = true, from = { center }, by = { Offset(width * 1.1f, height * 1.2f) })
        assertEquals(1, changes.size)
        assertEquals("page/1/move", changes.single().selector_id)
        assertEquals("page/6", changes.single().option)
    }
}
