package dev.centraid.android.room

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.input.TextFieldValue
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File

@RunWith(RobolectricTestRunner::class)
class NoteMarkupTest {
    private val fixture = JSONObject(File("../../contracts/screens/note-formatting.json").readText())

    @Test
    fun toolbarEditsKeepTheSharedUtf16SelectionAndEmitTheSource() {
        val cases = fixture.getJSONArray("edits")
        val covered = mutableSetOf<MarkdownFormatAction>()
        for (index in 0 until cases.length()) {
            val row = cases.getJSONObject(index)
            val name = row.getString("name")
            val key = row.getString("action")
            val action = MarkdownFormatAction.entries.single { it.key == if (key == "wikilink") "wiki" else key }
            covered += action
            val before = row.getString("before")
            val input = TextFieldValue(before, TextRange(row.getInt("start"), row.getInt("end")))
            val output = applyMarkdownAction(input, action)
            val start = row.getInt("newStart")
            assertEquals(name, row.getString("after"), output.text)
            assertEquals(name, TextRange(start, row.getInt("newEnd")), output.selection)
            val trigger = if (row.has("trigger")) DetectedNoteTrigger(row.getString("trigger"), "") else null
            assertEquals(name, trigger, detectNoteTrigger(output.text, output.selection.min))

            val state = NoteEditorState("", before, 7L)
            val edit = state.onEdit("", output, "base")
            if (before == output.text) {
                assertNull(name, edit)
            } else {
                assertEquals(name, row.getString("after"), edit?.body)
                assertEquals(name, start, edit?.caret)
                assertEquals(name, 8L, edit?.seq)
                assertEquals(name, "base", edit?.base_revision_id)
            }
        }
        assertEquals(MarkdownFormatAction.entries.toSet(), covered)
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
                androidx.compose.ui.unit.Density(1f), androidx.compose.ui.unit.TextUnit(16f, androidx.compose.ui.unit.TextUnitType.Sp),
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
            density, androidx.compose.ui.unit.TextUnit(16f, androidx.compose.ui.unit.TextUnitType.Sp),
        )
        val shown = transform.filter(AnnotatedString("- [ ] one\n- [x] two\nplain")).text
        val paragraphs = shown.paragraphStyles
        assertEquals(2, paragraphs.count { it.item.textIndent != null })
        paragraphs.filter { it.item.textIndent != null }.forEach {
            assertEquals(NOTE_CHECK_PITCH.value - 2f * NOTE_CHECK_SEAM_HEIGHT.value, it.item.lineHeight.value, 0.01f)
            assertEquals(NOTE_CHECK_TEXT_START.value, it.item.textIndent!!.restLine.value, 0.01f)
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
}
