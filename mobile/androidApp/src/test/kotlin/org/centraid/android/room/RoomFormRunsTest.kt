package org.centraid.android.room

import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomField
import centraid.core.v1.RoomFigure
import centraid.core.v1.RoomProse
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import centraid.core.v1.RoomToggle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomFormRunsTest {
    private val text = RoomField(text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_LINE))
    private val toggle = RoomField(toggle = RoomToggle(on = true))
    private val segments = RoomField(choice = RoomChoice(style = RoomChoiceStyle.ROOM_CHOICE_STYLE_SEGMENTED))
    private val swatches = RoomField(choice = RoomChoice(style = RoomChoiceStyle.ROOM_CHOICE_STYLE_SWATCHES))
    private val menu = RoomField(choice = RoomChoice(style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU))
    private val search = RoomField(text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_SEARCH))

    @Test
    fun valuesUnderLabelsShareOneCardAndATrackedControlStandsBare() {
        val fields = listOf(text, text, menu, segments, text, swatches)
        val runs = formRuns(fields, fields.indices.toList(), split = false)
        assertEquals(listOf(listOf(0, 1, 2), listOf(3), listOf(4), listOf(5)), runs.map { it.indices })
        assertEquals(listOf(true, false, true, false), runs.map { it.carded })
    }

    @Test
    fun largestTextGivesEveryFieldItsOwnCard() {
        val fields = listOf(text, toggle, text)
        val runs = formRuns(fields, fields.indices.toList(), split = true)
        assertEquals(listOf(listOf(0), listOf(1), listOf(2)), runs.map { it.indices })
        assertTrue(runs.all { it.carded })
    }

    @Test
    fun aQuickCaptureHoldsEveryFieldInOneRunWithoutACard() {
        val fields = listOf(text, segments, text)
        val runs = formRuns(fields, fields.indices.toList(), split = false, bare = true)
        assertEquals(listOf(listOf(0, 1, 2)), runs.map { it.indices })
        assertFalse(runs.single().carded)
    }

    @Test
    fun rowsAndFiguresOfAMixedSectionShareACard() {
        val row = RoomBlock(row = RoomRow(title = "Open tasks"))
        val figure = RoomBlock(figure = RoomFigure())
        val prose = RoomBlock(prose = RoomProse())
        val section = RoomSection(blocks = listOf(figure, row, row, prose, row))
        assertEquals(listOf(listOf(figure, row, row), listOf(prose), listOf(row)), sectionCards(section))
        assertEquals(5, sectionCards(section.copy(hue_key = "health")).size)
    }

    @Test
    fun aSearchBoxIsNotACardedField() {
        assertFalse(isCardable(search))
        assertTrue(isCardable(toggle))
    }
}
