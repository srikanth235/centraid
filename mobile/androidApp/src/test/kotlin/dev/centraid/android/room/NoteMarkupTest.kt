package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Test

class NoteMarkupTest {
    private val markup = NoteMarkup("- [x] See [[Packing list]] now")

    @Test
    fun marksBecomeBoxesAndLinkBracketsGo() {
        assertEquals("$NOTE_CHECK_SLOT" + "See Packing list now", markup.shown)
        assertEquals(listOf(true), markup.checks.map { it.checked })
    }

    @Test
    fun theCaretStaysOnItsCharacterAcrossTheMapping() {
        val packing = markup.raw.indexOf("Packing")
        assertEquals(markup.shown.indexOf("Packing") + 1, markup.originalToTransformed(packing + 1))
        assertEquals(packing + 1, markup.transformedToOriginal(markup.shown.indexOf("Packing") + 1))
        (0..markup.raw.length).forEach { assert(markup.originalToTransformed(it) in 0..markup.shown.length) }
        (0..markup.shown.length).forEach { assert(markup.transformedToOriginal(it) in 0..markup.raw.length) }
    }

    @Test
    fun theSourceShowsOnlyForTheTokenTheCaretIsIn() {
        val raw = "# Plan\nSee [[Packing list]] and **bold**"
        val link = raw.indexOf("Packing")
        assertEquals("Plan\nSee Packing list and bold", NoteMarkup(raw).shown)
        assertEquals("Plan\nSee [[Packing list]] and bold", NoteMarkup(raw, link..link).shown)
        assertEquals("# Plan\nSee Packing list and bold", NoteMarkup(raw, 3..3).shown)
    }

    @Test
    fun aChecklistLineShowsItsSourceOnlyWithTheCaretInsideTheMark() {
        val raw = "- [ ] Milk"
        assertEquals(NOTE_CHECK_SLOT + "Milk", NoteMarkup(raw, 6..6).shown)
        assertEquals(raw, NoteMarkup(raw, 3..3).shown)
    }
}
