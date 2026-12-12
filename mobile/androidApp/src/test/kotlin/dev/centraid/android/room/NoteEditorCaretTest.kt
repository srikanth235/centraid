package dev.centraid.android.room

import centraid.core.v1.RoomNoteEditor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
    fun aHashAndALetterIsATagTriggerAndAHeadingIsNot() {
        assertEquals(DetectedNoteTrigger("#", "tra"), detectNoteTrigger("Plan #tra", 9))
        assertEquals(DetectedNoteTrigger("#", ""), detectNoteTrigger("#", 1))
        assertNull(detectNoteTrigger("# Heading", 9))
        assertNull(detectNoteTrigger("item#3 and #1", 13))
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

    @Test
    fun missingLinkBarShowsOnlyOnTheLinkWithNoSuggestions() {
        val body = "Plan: [[Old plan]] then @Li"
        val editor = RoomNoteEditor(
            body = body,
            missing_label = "No note called Old plan",
            missing_start = "Plan: ".length,
            missing_end = "Plan: [[Old plan]]".length,
        )
        assertTrue(noteMissingShown(editor, "Plan: [[Ol".length, mentionOpen = false))
        assertFalse(noteMissingShown(editor, body.length, mentionOpen = false))
        assertFalse(noteMissingShown(editor, "Plan: [[Ol".length, mentionOpen = true))
        assertFalse(noteMissingShown(editor.copy(missing_end = 0, missing_start = 0), 0, mentionOpen = false))
    }
}
