package org.centraid.android.room

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteFormat
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File

@RunWith(RobolectricTestRunner::class)
class NoteMarkupTest {
    private val fixture = JSONObject(File("../../contracts/screens/note-formatting.json").readText())

    @Test
    fun returnContinuesAndEndsListsAtTheSharedUtf16Caret() {
        val cases = fixture.getJSONArray("returns")
        for (index in 0 until cases.length()) {
            val row = cases.getJSONObject(index)
            val text = row.getString("before")
            val at = row.getInt("caret")
            val incoming = TextFieldValue(text.replaceRange(at, at, "\n"), TextRange(at + 1))
            val value = continueNoteList(TextFieldValue(text, TextRange(at)), incoming)
            assertEquals(text, row.getString("after"), value.text)
            assertEquals(text, TextRange(row.getInt("newCaret")), value.selection)
        }
    }

    @Test
    fun fastEntryIncludesTheNextBoxBeforeThePreviousEditReturns() {
        val initial = RoomNoteEditor(body = "- [ ] ")
        val state = NoteEditorState(initial)
        var value = TextFieldValue(initial.body, TextRange(initial.body.length))
        val edits = listOf("Tea", "\n", "Coffee", "\n", "Milk").map { typed ->
            val text = value.text + typed
            value = continueNoteList(value, TextFieldValue(text, TextRange(text.length)))
            requireNotNull(state.onEdit("", value))
        }
        assertEquals("- [ ] Tea\n- [ ] ", edits[1].body)
        assertEquals("- [ ] Tea\n- [ ] Coffee\n- [ ] Milk", edits.last().body)
        for (edit in edits) {
            assertEquals(edit.body.length, edit.caret)
            assertFalse(state.takes(initial.copy(body = edit.body, accepted_seq = edit.seq), writing = true))
        }
    }

    @Test
    fun returnDoesNotRewritePastesComposingTextOrSelections() {
        val before = TextFieldValue("- [ ] Tea", TextRange(9))
        val pasted = TextFieldValue("- [ ] Tea\nCoffee\n", TextRange(17))
        val composing = TextFieldValue("- [ ] Tea\n", TextRange(10), TextRange(6, 9))
        val replacing = TextFieldValue("- [ ] \n", TextRange(7))
        assertEquals(pasted, continueNoteList(before, pasted))
        assertEquals(composing, continueNoteList(before, composing))
        assertEquals(replacing, continueNoteList(before.copy(selection = TextRange(6, 9)), replacing))
    }

    @Test
    fun theStyleMenuTicksWhatTheSelectionStandsIn() {
        val names = mapOf(
            "heading" to RoomNoteFormat.ROOM_NOTE_FORMAT_HEADING,
            "checklist" to RoomNoteFormat.ROOM_NOTE_FORMAT_CHECKLIST,
            "bullet" to RoomNoteFormat.ROOM_NOTE_FORMAT_BULLETS,
            "number" to RoomNoteFormat.ROOM_NOTE_FORMAT_NUMBERS,
            "bold" to RoomNoteFormat.ROOM_NOTE_FORMAT_BOLD,
            "italic" to RoomNoteFormat.ROOM_NOTE_FORMAT_ITALIC,
        )
        val cases = fixture.getJSONArray("styles")
        assertTrue(cases.length() > 0)
        for (index in 0 until cases.length()) {
            val row = cases.getJSONObject(index)
            val page = NotePage(RoomNoteEditor(body = row.getString("body")))
            val standing = NoteStanding(page, NoteSpot(0), TextRange(row.getInt("start"), row.getInt("end")))
            val expected = row.getJSONArray("on").let { on -> List(on.length()) { on.getString(it) } }
            assertEquals(row.toString(), expected.mapNotNull(names::get).toSet(), standing.inForce)
        }
    }

    @Test
    fun aListLineEditsWhereItReads() {
        val transform = MarkdownHighlightTransformation(
            Color.Black, Color.Gray, NoteChipPaints(emptyMap(), NoteChipPaint(Color.Blue, Color.Cyan)), Color.White, -1..-1,
            androidx.compose.ui.unit.Density(1f), 16.sp, 22.sp,
        ) { it.length * 5 }
        val shown = transform.filter(AnnotatedString("10. ten\n  - in\nplain")).text
        val indents = shown.paragraphStyles.mapNotNull { it.item.textIndent }.map { it.firstLine.value to it.restLine.value }
        assertEquals(listOf(0f to 25f, 10f to 35f), indents)
        val gaps = shown.spanStyles.filter { it.item.letterSpacing != androidx.compose.ui.unit.TextUnit.Unspecified }.map { shown.text.substring(it.start, it.end) to it.item.letterSpacing.value }
        assertEquals(listOf(" " to 5f, " " to 5f), gaps)
    }

    @Test
    fun olderAnswersAndOutsideChangesNeverReplaceWordsBeingWritten() {
        fun answer(body: String, accepted: Long, rev: Long = 0L) = RoomNoteEditor(body = body, accepted_seq = accepted, rev = rev)
        val state = NoteEditorState(answer("", 0L))
        state.onEdit("", TextFieldValue("rake"))
        state.onEdit("", TextFieldValue("rake the bed"))

        assertFalse(state.takes(answer("rake", 1L), writing = true))
        assertFalse(state.takes(answer("rake", 1L), writing = false))
        assertTrue("a pick the member made", state.takes(answer("rake the [[bed]]", 2L), writing = true))

        val outside = answer("raked", 2L, rev = 1L)
        assertFalse(state.takes(outside, writing = true))
        assertEquals("the core learns what was typed over", 0L, state.onEdit("", TextFieldValue("rake!"))?.rev)
        assertTrue(state.takes(answer("raked", 3L, rev = 1L), writing = false))
        assertEquals(1L, state.onEdit("", TextFieldValue("raked!"))?.rev)
    }

    @Test
    fun suggestionsFollowTheSharedCaretCases() {
        val cases = fixture.getJSONArray("suggestions")
        assertTrue(cases.length() > 0)
        for (index in 0 until cases.length()) {
            val row = cases.getJSONObject(index)
            val body = row.getString("body")
            val expected = if (row.has("trigger")) DetectedNoteTrigger(row.getString("trigger"), row.optString("query")) else null
            assertEquals(body, expected, detectNoteTrigger(body, row.getInt("caret")))
        }
    }

    @Test
    fun styledTextAndHiddenMarkersFollowTheSharedCaretCases() {
        val cases = fixture.getJSONArray("markup")
        assertTrue(cases.length() > 0)
        for (index in 0 until cases.length()) {
            val row = cases.getJSONObject(index)
            val body = row.getString("body")
            val caret = row.getInt("caret")
            val transform = MarkdownHighlightTransformation(
                Color.Black, Color.Gray, NoteChipPaints(emptyMap(), NoteChipPaint(Color.Blue, Color.Cyan)), Color.White, caret..caret,
                androidx.compose.ui.unit.Density(1f), 16.sp, 22.sp,
                String::length,
            )
            val shown = transform.filter(AnnotatedString(body)).text
            assertEquals(body, row.getString("shown"), shown.text)
            val italic = shown.spanStyles.filter { it.item.fontStyle == FontStyle.Italic }
                .map { shown.text.substring(it.start, it.end).trim('*') }
            val expected = row.getJSONArray("italic")
            assertEquals(body, List(expected.length()) { expected.getString(it) }, italic)
        }
    }

    @Test
    fun aChecklistLineEditsAtTheReadingRowPitch() {
        val density = androidx.compose.ui.unit.Density(1f)
        val transform = MarkdownHighlightTransformation(
            Color.Black, Color.Gray, NoteChipPaints(emptyMap(), NoteChipPaint(Color.Blue, Color.Cyan)), Color.White, -1..-1,
            density, 16.sp, 22.sp,
            String::length,
        )
        val shown = transform.filter(AnnotatedString("- [ ] one\n- [x] two\nplain")).text
        val paragraphs = shown.paragraphStyles
        assertEquals(2, paragraphs.count { it.item.textIndent != null })
        paragraphs.filter { it.item.textIndent != null }.forEach {
            assertEquals(NOTE_CHECK_PITCH.value - 2f * NOTE_CHECK_SEAM_HEIGHT.value, it.item.lineHeight.value, 0.01f)
            assertEquals(NOTE_CHECK_TEXT_START.value, it.item.textIndent!!.restLine.value, 0.01f)
        }
    }

    @Test
    fun largeTypeExpandsTheChecklistBeyondItsCompactPitch() {
        val density = androidx.compose.ui.unit.Density(1f, 2f)
        val transform = MarkdownHighlightTransformation(
            Color.Black, Color.Gray, NoteChipPaints(emptyMap(), NoteChipPaint(Color.Blue, Color.Cyan)), Color.White, -1..-1,
            density, 16.sp, 22.sp, String::length,
        )
        val shown = transform.filter(AnnotatedString("- [ ] Milk\n- [x] Bread")).text
        assertEquals(18f, NOTE_CHECK_SIZE.value, 0f)
        with(density) {
            val style = shown.paragraphStyles.first { it.item.textIndent != null }.item
            val pitch = style.lineHeight.toPx() + 2f * NOTE_CHECK_SEAM_HEIGHT.toPx()
            assertEquals(22.sp.toPx() + NOTE_STACK_GAP.toPx(), pitch, 0.1f)
        }
    }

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

    @Test
    fun aPlaceInADrawnLineIsThatPlaceInTheSource() {
        val source = "# Plan\n\n- [ ] Pack **two** hats\nBook [[Ferry]] now"
        assertEquals("# ".length, noteOffsetAt(source, 0, "Plan", 0))
        assertEquals("# Pl".length, noteOffsetAt(source, 0, "Plan", 2))
        assertEquals("# Plan\n\n- [ ] Pack **two** ha".length, noteOffsetAt(source, 2, "Pack ", "Pack two ha".length))
        assertEquals("# Plan\n\n- [ ] Pack **two** hats\nBook [[Fer".length, noteOffsetAt(source, 3, "Book ", "Book Fer".length))
        assertEquals(source.length, noteOffsetAt(source, 9, "gone", 0))
    }

    @Test
    fun aPastedLineBreakInATitleIsASpace() {
        val pasted = noteTitle(TextFieldValue("Trip\r\nto Lisbon", TextRange(6)))
        assertEquals(TextFieldValue("Trip to Lisbon", TextRange(5)), pasted)
    }

    @Test
    fun strikeHighlightAndWebLinksHideTheirMarksUntilTheCaretIsInside() {
        val raw = "~~old~~ ==new== [times](https://cp.pt/a) www.cp.pt."
        assertEquals("old new times www.cp.pt.", NoteMarkup(raw).shown)
        assertEquals("old new times$NOTE_LINK_SLOT www.cp.pt$NOTE_LINK_SLOT.", NoteMarkup(raw, arrows = true).shown)
        assertEquals("~~old~~ new times www.cp.pt.", NoteMarkup(raw, 3..3).shown)
        val link = raw.indexOf("times")
        assertEquals("old new [times](https://cp.pt/a) www.cp.pt$NOTE_LINK_SLOT.", NoteMarkup(raw, link..link, arrows = true).shown)
        val markup = NoteMarkup(raw, arrows = true)
        assertEquals("the caret stays before the arrow", markup.shown.indexOf(NOTE_LINK_SLOT), markup.originalToTransformed(raw.indexOf("](")))
        (0..markup.shown.length).forEach { assertTrue(markup.transformedToOriginal(it) in 0..raw.length) }
    }

    @Test
    fun onlyWebMailAndPhoneAddressesAreLinks() {
        val links = listOf(
            "[a](javascript:x)" to 0, "[a](file:///etc)" to 0, "[a](https://)" to 0, "[a](x.org)" to 0,
            "[a](mailto:a@x.org)" to 1, "[a](tel:112)" to 1, "https://x.org" to 1, "www.x" to 0, "`www.x.org`" to 0,
        )
        links.forEach { (raw, count) -> assertEquals(raw, count, NoteMarkup(raw).links.size) }
    }

    @Test
    fun anIndentedChecklistLineKeepsItsBoxAndItsDepth() {
        val markup = NoteMarkup("- [ ] Bags\n  - [x] Rain jacket")
        assertEquals("${NOTE_CHECK_SLOT}Bags\n${NOTE_CHECK_SLOT}Rain jacket", markup.shown)
        assertEquals(listOf(0, 1), markup.checks.map { it.depth })
        assertEquals("- [ ] Bags\n  ".length, markup.checks[1].from)
    }
}
