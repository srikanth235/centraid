package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NoteEditorCaretTest {
    @Test
    fun caretLandsAfterThePickedMentionMidLine() {
        val old = "Call @Li about the trip"
        val new = "Call [[Lia Moreno]] about the trip"
        val caret = caretAfterRemoteBody(old, new)
        assertEquals("Call [[Lia Moreno]]".length, caret)
        assertNull(detectNoteTrigger(new, caret))
    }

    @Test
    fun caretLandsAtTheEndWhenTheTriggerClosedTheBody() {
        val new = "Call [[Lia Moreno]]"
        val caret = caretAfterRemoteBody("Call @Li", new)
        assertEquals(new.length, caret)
        assertNull(detectNoteTrigger(new, caret))
    }

    @Test
    fun suffixDoesNotOverlapThePrefix() {
        assertEquals(3, caretAfterRemoteBody("aa", "aaa"))
        assertEquals(1, caretAfterRemoteBody("aaa", "a"))
    }

    @Test
    fun countsUtf16Units() {
        val old = "😀 @Li 😀"
        val new = "😀 [[Lia]] 😀"
        assertEquals("😀 [[Lia]]".length, caretAfterRemoteBody(old, new))
    }

    @Test
    fun identicalBodiesKeepTheCaretAtTheEnd() {
        assertEquals(4, caretAfterRemoteBody("same", "same"))
    }
}
