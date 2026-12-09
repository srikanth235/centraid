package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Test

class NoteMarkupTest {
    private val markup = NoteMarkup("- [x] See [[Packing list]] now")

    @Test
    fun marksBecomeBoxesAndLinkBracketsGo() {
        assertEquals("◉ See Packing list now", markup.shown)
    }

    @Test
    fun theCaretStaysOnItsCharacterAcrossTheMapping() {
        val packing = markup.raw.indexOf("Packing")
        assertEquals(markup.shown.indexOf("Packing") + 1, markup.originalToTransformed(packing + 1))
        assertEquals(packing + 1, markup.transformedToOriginal(markup.shown.indexOf("Packing") + 1))
        (0..markup.raw.length).forEach { assert(markup.originalToTransformed(it) in 0..markup.shown.length) }
        (0..markup.shown.length).forEach { assert(markup.transformedToOriginal(it) in 0..markup.raw.length) }
    }
}
