package org.centraid.android.room

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import centraid.core.v1.RoomNoteEdited
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteFormatted
import centraid.core.v1.RoomNotePart
import centraid.core.v1.RoomNotePartKind
import centraid.core.v1.RoomNotePlace
import centraid.core.v1.RoomRichAlign
import centraid.core.v1.RoomRichCell
import centraid.core.v1.RoomRichCode
import centraid.core.v1.RoomRichRow
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichTable
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private const val TABLE = "| Cost | Paid by |\n| --- | ---: |\n| Bus | Me |"
private const val CODE = "```sh\ncd ~\n```"

/** The page the core would send for words, a table, words, a code block and words. */
internal fun partsEditor(first: String = "It cost:\n", second: String = "\nThen\n", third: String = "\nBye"): RoomNoteEditor {
    val body = "$first\n$TABLE\n$second\n$CODE\n$third"
    fun words(start: Int, text: String) = RoomNotePart(kind = RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT, start = start, end = start + text.length)
    val table = first.length + 1
    fun cell(text: String) = (body.indexOf("| $text", table) + 2).let {
        RoomRichCell(spans = listOf(RoomRichSpan(text = text)), text = text, start = it, end = it + text.length)
    }
    val after = table + TABLE.length + 1
    val code = after + second.length + 1
    val inside = code + "```sh\n".length
    val last = code + CODE.length + 1
    return RoomNoteEditor(
        selector_id = "editor", title = "Trip", body = body,
        parts = listOf(
            words(0, first),
            RoomNotePart(
                kind = RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE, start = table, end = table + TABLE.length,
                table = RoomRichTable(
                    aligns = listOf(RoomRichAlign.ROOM_RICH_ALIGN_START, RoomRichAlign.ROOM_RICH_ALIGN_END),
                    rows = listOf(RoomRichRow(listOf(cell("Cost"), cell("Paid by"))), RoomRichRow(listOf(cell("Bus"), cell("Me")))),
                ),
            ),
            words(after, second),
            RoomNotePart(
                kind = RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE, start = code, end = code + CODE.length,
                code = RoomRichCode(label = "Shell", text = "cd ~", start = inside, end = inside + 4),
            ),
            words(last, third),
        ),
    )
}

class NotePartsTest {
    private val edits = mutableListOf<RoomNoteEdited>()
    private val formats = mutableListOf<RoomNoteFormatted>()

    private fun writer(editor: RoomNoteEditor) = NoteWriter(editor, "editor").also { writer ->
        writer.send = { event ->
            event.note_edit?.let(edits::add)
            event.note_format?.let(formats::add)
        }
    }

    private fun NoteWriter.type(text: String) {
        val at = entry.selection
        take(spot, TextFieldValue(entry.text.replaceRange(at.min, at.max, text), TextRange(at.min + text.length)))
    }

    @Test
    fun typingInOnePartMovesTheOnesAfterIt() {
        val editor = partsEditor()
        val page = NotePage(editor)
        val grown = page.write("Bus and tram", NoteSpot(1, 1, 0))
        assertEquals(editor.body.replace("| Bus |", "| Bus and tram |"), grown.body)
        assertEquals("Me", grown.range(NoteSpot(1, 1, 1))!!.let(grown.body::substring))
        assertEquals("\nThen\n", grown.words(NoteSpot(2)))
        assertEquals("cd ~", grown.range(NoteSpot(3))!!.let(grown.body::substring))
        assertEquals("\nBye", grown.words(NoteSpot(4)))
        assertEquals("the cells above stay", page.cell(NoteSpot(1, 0, 1)), grown.cell(NoteSpot(1, 0, 1)))

        val again = grown.write("It all cost:\n", NoteSpot(0)).write("cd ~/Pictures\nls", NoteSpot(3))
        assertEquals("Bus and tram", again.range(NoteSpot(1, 1, 0))!!.let(again.body::substring))
        assertEquals("cd ~/Pictures\nls", again.range(NoteSpot(3))!!.let(again.body::substring))
        assertEquals("\nBye", again.words(NoteSpot(4)))
    }

    @Test
    fun aBarTypedInACellIsWrittenEscapedAndCountedForTheCaret() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 1, 0), within = null)
        writer.type("|Tram")
        assertEquals("Bus|Tram", writer.entry.text)
        assertTrue(edits.last().body.contains("| Bus\\|Tram | Me |"))
        assertEquals(edits.last().body.indexOf("Bus\\|Tram") + "Bus\\|Tram".length, edits.last().caret)
        assertEquals(TextRange(8), writer.page.words(writer.selection, writer.spot))
    }

    @Test
    fun aCellItsRowLacksIsWrittenWithTheBarsBeforeIt() {
        val body = "| a | b | c |\n| --- | --- | --- |\n| d |"
        fun cell(text: String, start: Int) = RoomRichCell(text = text, start = start, end = start + text.length)
        val end = body.length - 2
        val page = NotePage(
            RoomNoteEditor(
                body = body,
                parts = listOf(
                    RoomNotePart(
                        kind = RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE, end = body.length,
                        table = RoomRichTable(
                            aligns = List(3) { RoomRichAlign.ROOM_RICH_ALIGN_START },
                            rows = listOf(
                                RoomRichRow(listOf(cell("a", 2), cell("b", 6), cell("c", 10))),
                                RoomRichRow(listOf(cell("d", body.indexOf("d")), cell("", end), cell("", end))),
                            ),
                        ),
                    ),
                ),
            ),
        )
        val written = page.write("x", NoteSpot(0, 1, 2))
        assertEquals("| a | b | c |\n| --- | --- | --- |\n| d |  | x |", written.body)
        assertEquals("x", written.range(NoteSpot(0, 1, 2))!!.let(written.body::substring))
    }

    @Test
    fun theKeysFollowTheCaret() {
        val editor = partsEditor(first = "It cost:\n- Bus\n  - Tram\n")
        val page = NotePage(editor)
        fun at(spot: NoteSpot, words: Int = 0) = NoteStanding(page, spot, TextRange(words))
        assertEquals(RoomNotePlace.ROOM_NOTE_PLACE_TEXT, at(NoteSpot(0)).place)
        val list = at(NoteSpot(0), "It cost:\n- B".length)
        assertEquals(RoomNotePlace.ROOM_NOTE_PLACE_LIST, list.place)
        assertTrue("the first item stays at the margin", RoomNoteFormat.ROOM_NOTE_FORMAT_OUTDENT in list.idle && RoomNoteFormat.ROOM_NOTE_FORMAT_INDENT in list.idle)
        val under = at(NoteSpot(0), "It cost:\n- Bus\n  - T".length)
        assertFalse(RoomNoteFormat.ROOM_NOTE_FORMAT_OUTDENT in under.idle)
        assertTrue("one level under the item above", RoomNoteFormat.ROOM_NOTE_FORMAT_INDENT in under.idle)
        val cell = at(NoteSpot(1, 1, 1))
        assertEquals(RoomNotePlace.ROOM_NOTE_PLACE_TABLE, cell.place)
        assertEquals(setOf(RoomNoteFormat.ROOM_NOTE_FORMAT_ALIGN_END), cell.inForce)
        assertEquals(RoomNotePlace.ROOM_NOTE_PLACE_CODE, at(NoteSpot(3)).place)
    }

    @Test
    fun returnInACellAsksForTheNextOneAndTypesNothing() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 1, 0), within = null)
        writer.type("\n")
        assertEquals("Bus", writer.entry.text)
        assertEquals(emptyList<RoomNoteEdited>(), edits)
        val sent = formats.single()
        assertEquals(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL, sent.format)
        assertEquals(writer.page.range(NoteSpot(1, 1, 0))!!.last + 1, sent.start)
    }

    @Test
    fun backspaceAfterATableAsksTheCoreAndElsewhereIsTheKeyboards() {
        val writer = writer(partsEditor())
        writer.write(writer.page.parts[2].start)
        assertTrue(writer.backspaces(NoteSpot(2)))
        assertEquals(RoomNoteFormat.ROOM_NOTE_FORMAT_BACK, formats.single().format)
        writer.answer(partsEditor().copy(accepted_seq = formats.single().seq, caret = writer.page.parts[2].start + 1))
        writer.take(NoteSpot(2), TextFieldValue("\nThen\n", TextRange(1)))
        assertFalse(writer.backspaces(NoteSpot(2)))
        writer.take(NoteSpot(2), TextFieldValue("Then\n", TextRange(0)))
        assertEquals("the table would take the words as a row", 2, formats.size)
        assertEquals("\nThen\n", writer.page.words(NoteSpot(2)))
        writer.write(0)
        assertFalse(writer.backspaces(NoteSpot(0)))
    }

    @Test
    fun theCoresCaretComesWithItsWordsAndAnOldAnswerIsLeft() {
        val editor = partsEditor()
        val writer = writer(editor)
        writer.write(NoteSpot(1, 0, 0), within = null)
        writer.format(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL)
        val place = editor.parts[1].table!!.rows[0].cells[1]
        writer.answer(editor)
        assertEquals("no answer yet", NoteSpot(1, 0, 0), writer.spot)
        writer.answer(editor.copy(accepted_seq = formats.single().seq, caret = place.start, caret_end = place.end))
        assertEquals(NoteSpot(1, 0, 1), writer.spot)
        assertEquals(TextRange(0, "Paid by".length), writer.entry.selection)
    }

    @Test
    fun columnsShareTheRoomAndNeverBreakAWord() {
        assertEquals("spare room is shared", listOf(100, 100, 100), NoteTableWidths.fit(listOf(50, 50, 50), listOf(40, 40, 40), 300))
        assertEquals("the widest give way", listOf(50, 125, 125), NoteTableWidths.fit(listOf(50, 400, 300), listOf(40, 60, 60), 300))
        assertEquals("a word keeps its room", listOf(50, 200, 50), NoteTableWidths.fit(listOf(50, 400, 300), listOf(40, 200, 40), 300))
        assertEquals("too many columns scroll", listOf(200, 200), NoteTableWidths.fit(listOf(200, 200), listOf(180, 180), 300))
    }
}
