package org.centraid.android.room

import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomSectionStyle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomListItemsTest {
    private val row = RoomRow(selector_id = "row/one", title = "One")
    private val rows = listOf(RoomBlock(row = row), RoomBlock(row = row.copy(selector_id = "row/two")))
    private val section = RoomSection(selector_id = "letter/A", blocks = rows, rail = true, next_page_selector_id = "a/more")

    @Test
    fun repeatedSelectorsKeepTheirOwnHeadingCornersAndPagination() {
        val next = section.copy(selector_id = "letter/B", blocks = rows.take(1), next_page_selector_id = "b/more")
        val items = roomListItems(listOf(RoomBlock(section = section), RoomBlock(section = next)), DOC_COLUMNS)
        assertEquals(listOf("letter/A", "row/one", "row/two", "letter/B", "row/one"), items.map { it.anchor })
        assertEquals(listOf(0, 3), items.indices.filter { items[it].block.section?.rail == true })
        assertTrue(items[1].first)
        assertFalse(items[1].last)
        assertFalse(items[2].first)
        assertTrue(items[4].first && items[4].last)
        assertEquals(listOf("a/more", "b/more"), items.filter { it.last }.map { it.group?.next_page_selector_id })
    }

    @Test
    fun sectionsWithSharedLayoutOrGestureStateStayTogether() {
        val mixed = rows + RoomBlock(form = RoomForm())
        val moving = rows + RoomBlock(row = row.copy(move_selector_id = "move"))
        val boxes = rows + RoomBlock(row = row.copy(box_hue = "neutral"))
        val sections = listOf(
            section.copy(blocks = mixed),
            section.copy(blocks = moving),
            section.copy(blocks = boxes),
            section.copy(blocks = emptyList()),
            section.copy(pinned = true),
            section.copy(hue_key = "notes"),
            section.copy(style = RoomSectionStyle.ROOM_SECTION_STYLE_CARD),
        )
        val blocks = sections.map { RoomBlock(section = it) }
        val items = roomListItems(blocks, DOC_COLUMNS)
        assertEquals(blocks, items.map { it.block })
        items.forEach { assertNull(it.group) }
    }

    @Test
    fun changingColumnCountKeepsTheSavedDocumentVisibleAndThePartialLineLast() {
        val cards = (0 until 8).map { RoomDocCard(selector_id = "doc/$it") }
        val docs = RoomBlock(doc_cards = RoomDocCards(cards = cards))
        val blocks = listOf(RoomBlock(section = RoomSection(selector_id = "docs", blocks = listOf(docs))))
        val wide = roomListItems(blocks, DOC_COLUMNS)
        val largeText = roomListItems(blocks, 1)
        assertEquals(listOf(0, 3, 3, 2), wide.map { it.cards.size })
        assertEquals(cards, wide.flatMap { it.cards })
        assertEquals(cards, largeText.flatMap { it.cards })
        assertTrue(wide.last().last && largeText.last().last)
        val search = listOf("recent", "folder")
        val anchors = search + wide.map { it.anchor }
        assertEquals(4, roomAnchorIndex("doc/5", anchors, wide, search.size))
        assertEquals(5, roomAnchorIndex("doc/7", anchors, wide, search.size))
        assertEquals(-1, roomAnchorIndex("doc/removed", anchors, wide, search.size))
        assertEquals(4, roomAnchorIndex(wide[2].anchor, largeText.map { it.anchor }, largeText, 0))
    }
}
