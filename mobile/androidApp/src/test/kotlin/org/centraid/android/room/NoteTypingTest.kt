package org.centraid.android.room

import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteKey
import centraid.core.v1.RoomNoteKeys
import centraid.core.v1.RoomNotePart
import centraid.core.v1.RoomNotePartKind
import centraid.core.v1.RoomNotePlace
import centraid.core.v1.RoomRichAlign
import centraid.core.v1.RoomRichCell
import centraid.core.v1.RoomRichRow
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichTable
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowInputMethodManager

/** Typing goes on while the core has not answered yet, and none of it may be lost, doubled or put in the old place. */
class NoteTypingTest {
    private val events = mutableListOf<RoomCanvasEvent>()
    private val edits get() = events.mapNotNull { it.note_edit }
    private val formats get() = events.mapNotNull { it.note_format }

    private fun writer(editor: RoomNoteEditor) = NoteWriter(editor, "editor").also { it.send = events::add }

    /** The keyboard's side of an editor: it goes on from its own words until it is given others. */
    private inner class Keyboard(val writer: NoteWriter, val here: NoteSpot = writer.spot) {
        var value = writer.entry

        init {
            writer.give = { from, to ->
                assertEquals("the page knows what the keyboard holds", value, from)
                now(to)
            }
        }

        fun pause() {
            writer.sought()
            writer.drew(writer.spot, here)
        }

        fun type(text: String) = text.forEach { letter ->
            val at = value.selection
            now(TextFieldValue(value.text.replaceRange(at.min, at.max, letter.toString()), TextRange(at.min + 1)))
        }

        fun back() {
            if (writer.backspaces(here)) return
            val at = value.selection.min
            now(TextFieldValue(value.text.removeRange(at - 1, at), TextRange(at - 1)))
        }

        fun now(next: TextFieldValue) {
            value = next
            writer.take(here, next)
        }
    }

    private fun NoteWriter.cell(row: Int, column: Int) = page.words(NoteSpot(1, row, column))

    private fun RoomNoteEditor.at(seq: Long, row: Int, column: Int) =
        copy(accepted_seq = seq, caret = parts[1].table!!.rows[row].cells[column].end)

    private fun NoteWriter.asked() = RoomNoteEditor(title = title.text, body = page.body, parts = page.parts, selector_id = "editor")

    @Test
    fun lettersTypedAfterAReturnInACellWaitForTheNextCell() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 0, 0), within = null)
        val keyboard = Keyboard(writer)
        keyboard.type("\nab\nc")
        assertEquals("only the first Return has gone", 1, formats.size)
        assertEquals(0, edits.size)
        assertEquals("the page does not draw them in the old cell", "Cost", writer.entry.text)
        assertEquals("the keyboard keeps what it wrote", "ab\nc", writer.buffered(NoteSpot(1, 0, 0))!!.text)

        writer.answer(partsEditor().at(formats.last().seq, 0, 1))
        assertEquals("Paid byab", writer.cell(0, 1))
        assertEquals(2, formats.size)
        assertEquals("the second Return follows the letters", edits.last().seq + 1, formats.last().seq)
        writer.answer(writer.asked().at(formats.last().seq, 1, 0))
        assertEquals("Busc", writer.cell(1, 0))
        assertEquals("Cost", writer.cell(0, 0))
        assertEquals(edits.last().body.indexOf("Busc") + 4, edits.last().caret)
        assertEquals(0L, writer.awaited)
    }

    @Test
    fun lettersTypedAfterInsertingATableOrCodeAreItsFirst() {
        for ((key, spot, words) in listOf(
            Triple(RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_TABLE, NoteSpot(1, 0, 0), "abCost"),
            Triple(RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_CODE, NoteSpot(3), "abcd ~"),
        )) {
            events.clear()
            val writer = writer(RoomNoteEditor(selector_id = "editor", body = "It cost:\n", focused = true))
            val keyboard = Keyboard(writer)
            writer.format(key)
            keyboard.type("a")
            val after = partsEditor()
            writer.answer(after.copy(accepted_seq = formats.single().seq, caret = NotePage(after).range(spot)!!.first))
            keyboard.type("b")
            assertEquals("a letter from the old editor still finds the caret", spot, writer.spot)
            assertEquals(words, writer.entry.text)
            assertEquals("It cost:\n", writer.page.words(NoteSpot(0)))
            assertTrue(edits.all { "| --- |" in it.body })
        }
    }

    @Test
    fun aReturnThatLeavesACodeBlockIsAnsweredBeforeTheNextLetters() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(3), within = null)
        writer.write(writer.page.range(NoteSpot(3))!!.last + 1)
        val keyboard = Keyboard(writer)
        keyboard.type("\n")
        assertEquals("a line of code goes on", 0L, writer.awaited)
        keyboard.type("\nBy")
        assertEquals("cd ~\n\n", writer.page.words(NoteSpot(3)))
        val after = partsEditor(third = "\n\nBye")
        writer.answer(after.copy(accepted_seq = edits.last().seq, caret = after.parts[4].start + 1))
        assertEquals("\nBy\nBye", writer.page.words(NoteSpot(4)))
        assertEquals("cd ~", writer.page.words(NoteSpot(3)))

        assertTrue(NotePage(RoomNoteEditor(body = "```sh\n")).opensOrLeavesCode(NoteSpot(0), 6))
        assertFalse(NotePage(RoomNoteEditor(body = "sh\n\n")).opensOrLeavesCode(NoteSpot(0), 4))
    }

    @Test
    fun aBackspaceTakesBackAHeldLetterAndThenActsWhereTheCaretIs() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 0, 0), within = null)
        val keyboard = Keyboard(writer)
        keyboard.type("\nab")
        keyboard.back()
        keyboard.back()
        keyboard.back()
        keyboard.type("z")
        writer.answer(partsEditor().at(formats.single().seq, 0, 1))
        assertEquals("Paid bz", writer.cell(0, 1))
        assertEquals("Cost", writer.cell(0, 0))
    }

    @Test
    fun aWordBeingComposedGoesOnInTheNewPlaceAndIsNotDoubled() {
        val writer = writer(partsEditor(first = "It cos"))
        writer.write(6)
        val keyboard = Keyboard(writer)
        keyboard.now(TextFieldValue("It cos", TextRange(6), TextRange(3, 6)))
        writer.format(RoomNoteFormat.ROOM_NOTE_FORMAT_BOLD)
        keyboard.now(TextFieldValue("It cost", TextRange(7), TextRange(3, 7)))
        writer.answer(partsEditor(first = "It **cos**").copy(accepted_seq = formats.single().seq, caret = 8))
        assertEquals("It **cost**", writer.entry.text)
        keyboard.now(TextFieldValue("It costs", TextRange(8), TextRange(3, 8)))
        keyboard.now(TextFieldValue("It costs ", TextRange(9)))
        assertEquals("It **costs **", writer.entry.text)

        keyboard.pause()
        assertEquals(writer.entry, keyboard.value)
        keyboard.now(writer.entry.copy(composition = TextRange(5, 10)))
        writer.format(RoomNoteFormat.ROOM_NOTE_FORMAT_CHECKLIST)
        keyboard.now(TextFieldValue("It **Costs a**", TextRange(12)))
        writer.answer(partsEditor(first = "- [ ] It **costs **").copy(accepted_seq = formats.last().seq, caret = 17))
        assertEquals("a word put right is put right where it went", "- [ ] It **Costs a**", writer.entry.text)
    }

    @Test
    fun aWordPutRightLaterChangesOnlyWhatWasTypedInTheNewPlace() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 0, 0), within = null)
        val keyboard = Keyboard(writer)
        keyboard.now(TextFieldValue("Cost", TextRange(4), TextRange(0, 4)))
        writer.format(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL)
        keyboard.now(TextFieldValue("Costt", TextRange(5), TextRange(0, 5)))
        writer.answer(partsEditor().at(formats.single().seq, 0, 1))
        assertEquals("Paid byt", writer.cell(0, 1))
        assertNull("the word is not the new cell's", writer.entry.composition)
        keyboard.pause()
        assertEquals("a word being composed stays the keyboard's", "Costt", keyboard.value.text)
        keyboard.now(TextFieldValue("Costta", TextRange(6), TextRange(0, 6)))
        keyboard.now(TextFieldValue("Coastal ", TextRange(8)))
        assertEquals("Cost", writer.cell(0, 0))
        assertEquals("Paid bytal ", writer.cell(0, 1))
        writer.drew(writer.spot, keyboard.here)
        assertEquals("nothing is put in while letters come", "Coastal ", keyboard.value.text)
        keyboard.pause()
        assertEquals("Paid bytal ", keyboard.value.text)
    }

    @Test
    fun aKeyGivesTheKeyboardAnEmptyPageSoThatTheNextWordIsItsOwn() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 0, 0), within = null)
        writer.focusChanged(writer.spot, writer.page.kind(writer.spot), writer.spot, focused = true)
        val keyboard = Keyboard(writer)
        writer.typed(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL)
        assertEquals("", keyboard.value.text)
        keyboard.now(TextFieldValue("fer", TextRange(3), TextRange(0, 3)))
        writer.answer(partsEditor().at(formats.single().seq, 0, 1))
        keyboard.now(TextFieldValue("ferr", TextRange(4), TextRange(0, 4)))
        keyboard.now(TextFieldValue("Ferry ", TextRange(6)))
        assertEquals("Paid byFerry ", writer.cell(0, 1))
        keyboard.pause()
        assertEquals("Paid byFerry ", keyboard.value.text)
    }

    @Test
    fun aFastLineIsSentLetterByLetterSoThatUndoEndsAtWords() {
        val writer = writer(partsEditor(first = ""))
        writer.write(0)
        val keyboard = Keyboard(writer)
        writer.format(RoomNoteFormat.ROOM_NOTE_FORMAT_BULLETS)
        keyboard.type("ring shoes. Brin")
        writer.answer(partsEditor(first = "- ").copy(accepted_seq = formats.single().seq, caret = 2))
        val lines = edits.map { it.body.substringBefore("\n| ") }
        assertEquals("ring shoes. Brin".indices.map { "- " + "ring shoes. Brin".take(it + 1) }, lines)
    }

    @Test
    fun lettersTypedBeforeAListMarkIsDrawnComeAfterIt() {
        val writer = writer(partsEditor(first = "- one"))
        writer.write(5)
        val keyboard = Keyboard(writer)
        keyboard.type("\ntwo")
        assertEquals("- one\n- two", writer.entry.text)
        keyboard.pause()
        keyboard.type("!")
        assertEquals("- one\n- two!", edits.last().body.substringBefore("\n| "))
    }

    @Test
    fun aCoreThatNeverAnswersHoldsNothingForGood() {
        val writer = writer(partsEditor())
        writer.write(NoteSpot(1, 0, 0), within = null)
        val keyboard = Keyboard(writer)
        writer.format(RoomNoteFormat.ROOM_NOTE_FORMAT_ROW_BELOW)
        keyboard.type("s")
        assertEquals(0, edits.size)
        writer.goOn()
        assertEquals("Costs", writer.cell(0, 0))
        assertEquals(1, edits.size)
    }

    @Test
    fun onlyWhatTheLinkSheetOrThePickerWroteBringsTheKeyboardBack() {
        val before = partsEditor()
        val after = partsEditor(first = "It costs:\n")
        for (key in listOf(RoomNoteFormat.ROOM_NOTE_FORMAT_LINK, RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_PHOTO)) {
            for (cancelled in listOf(false, true)) {
                events.clear()
                val writer = writer(before)
                writer.write(0)
                val field = Any()
                writer.focusChanged(NoteSpot(0), writer.page.kind(NoteSpot(0)), field, focused = true)
                writer.format(key)
                val seq = formats.single().seq
                writer.focusChanged(NoteSpot(0), writer.page.kind(NoteSpot(0)), field, focused = false)
                writer.answer(before.copy(accepted_seq = seq), covered = true)
                if (cancelled) writer.answer(before.copy(accepted_seq = seq), covered = false)
                assertFalse(writer.editing)
                writer.answer(after.copy(accepted_seq = seq), covered = false)
                assertEquals("$key cancelled: $cancelled", !cancelled, writer.editing)
            }
        }
    }
}

/** A note that is one table. The core answers when it is told to. */
private class LateCore(rows: List<List<String>>) {
    private val asked = ArrayDeque<RoomCanvasEvent>()
    var shown by mutableStateOf(editor(rows, 0L, 0 to 0))
        private set
    val waiting get() = asked.size
    val rows get() = shown.parts[0].table!!.rows.map { row -> row.cells.map { it.text } }

    fun hear(event: RoomCanvasEvent) {
        if (event.note_edit != null || event.note_format != null) asked += event
    }

    fun answer() {
        val event = asked.removeFirstOrNull() ?: return
        event.note_edit?.let { edit ->
            val lines = edit.body.lines().filterIndexed { index, line -> index != 1 && line.isNotEmpty() }
            shown = editor(lines.map { line -> line.removeSurrounding("|").split("|").map { it.removeSurrounding(" ") } }, edit.seq, null)
        }
        event.note_format?.let { key ->
            val cells = shown.parts[0].table!!.rows.flatMapIndexed { row, held -> held.cells.mapIndexed { column, cell -> Triple(row, column, cell.start) } }
            val at = cells.indexOfLast { it.third <= key.start }
            shown = if (key.format == RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL) {
                editor(rows, key.seq, cells[at + 1].let { it.first to it.second })
            } else {
                val row = cells[at].first + 1
                editor(rows.take(row) + listOf(rows[0].map { "" }) + rows.drop(row), key.seq, row to 0)
            }
        }
    }

    private fun editor(rows: List<List<String>>, seq: Long, caret: Pair<Int, Int>?): RoomNoteEditor {
        val body = StringBuilder()
        val held = rows.mapIndexed { index, row ->
            val cells = row.map { text ->
                val start = body.append("| ").length
                body.append(text).append(' ')
                RoomRichCell(spans = listOf(RoomRichSpan(text = text)), text = text, start = start, end = start + text.length)
            }
            body.append("|\n")
            if (index == 0) body.append("| --- ".repeat(row.size)).append("|\n")
            RoomRichRow(cells)
        }
        val table = RoomRichTable(aligns = rows[0].map { RoomRichAlign.ROOM_RICH_ALIGN_START }, rows = held)
        return RoomNoteEditor(
            selector_id = "editor", body = body.toString(), accepted_seq = seq, focused = true,
            caret = caret?.let { held[it.first].cells[it.second].end },
            parts = listOf(RoomNotePart(kind = RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE, end = body.length, table = table)),
            keys = listOf(RoomNoteKeys(RoomNotePlace.ROOM_NOTE_PLACE_TABLE, listOf(noteKey("below", RoomNoteFormat.ROOM_NOTE_FORMAT_ROW_BELOW)))),
        )
    }
}

private fun noteKey(id: String, format: RoomNoteFormat) =
    RoomNoteKey(action = RoomAction(selector_id = "key/$id", label = id, icon = "Bold", enabled = true), format = format)

@Implements(InputMethodManager::class)
class CountedKeyboard : ShadowInputMethodManager() {
    @Implementation
    override fun restartInput(view: View?) {
        restarts++
    }

    companion object {
        var restarts = 0
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34], shadows = [CountedKeyboard::class])
class NoteTypingCanvasTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val events = mutableListOf<RoomCanvasEvent>()

    private fun connection(): InputConnection = rule.runOnUiThread {
        val root = rule.activity.window.decorView.findViewById<ViewGroup>(android.R.id.content).getChildAt(0) as ComposeView
        root.getChildAt(0).onCreateInputConnection(EditorInfo())!!
    }

    private fun settle(core: LateCore) {
        rule.waitForIdle()
        while (core.waiting > 0) {
            rule.runOnUiThread { core.answer() }
            rule.waitForIdle()
        }
    }

    /** Types [strokes] through one connection, as a keyboard does, with every answer from the first to the last possible moment late. */
    private fun typedLate(expected: List<List<String>>, strokes: List<InputConnection.() -> Unit>) {
        var core by mutableStateOf(LateCore(expected.map { row -> row.map { "" } }))
        rule.setContent { CentraidTheme(dark = false) { key(core) { NoteEditorCanvas(core.shown, {}, {}, core::hear) } } }
        for (late in 0..strokes.size) for (drawn in listOf(true, false)) {
            rule.runOnIdle { core = LateCore(expected.map { row -> row.map { "" } }) }
            rule.onNodeWithTag("editor-body-0").assertIsFocused()
            val line = connection()
            CountedKeyboard.restarts = 0
            strokes.forEachIndexed { index, stroke ->
                rule.runOnUiThread { line.stroke() }
                if (drawn) rule.waitForIdle()
                if (index >= late) rule.runOnUiThread { core.answer() }
            }
            settle(core)
            assertEquals("answers $late strokes late, drawn between: $drawn", expected, core.rows)
            assertEquals("a keyboard that is started again loses what it was sending", 0, CountedKeyboard.restarts)

            rule.mainClock.advanceTimeBy(NOTE_LULL_MS + 100L)
            rule.onNodeWithTag("editor-body-0").assertIsFocused()
            rule.runOnUiThread {
                line.finishComposingText()
                line.commitText("!", 1)
            }
            settle(core)
            assertEquals("the keyboard goes on from the words of its cell", expected.last().last() + "!", core.rows.last().last())
        }
    }

    private fun composed(word: String): List<InputConnection.() -> Unit> = word.indices.map { end -> { setComposingText(word.take(end + 1), 1) } }

    private val next: InputConnection.() -> Unit = {
        finishComposingText()
        performEditorAction(EditorInfo.IME_ACTION_NEXT)
    }

    @Test
    fun everyLetterIsInItsCellHoweverLateTheCoreAnswers() = typedLate(
        listOf(listOf("Paid by", "Tram 28"), listOf("Rui", "Me")),
        "Paid by\nTram 28\nRui\nMe".map { letter -> { commitText(letter.toString(), 1) } },
    )

    @Test
    fun composedCorrectedAndSwipedWordsAreWrittenOnceInTheirCells() = typedLate(
        listOf(listOf("Paid by", "Tram 28"), listOf("Rui and Ana", "Me")),
        composed("Piad") + listOf<InputConnection.() -> Unit>({ commitText("Paid ", 1) }) + composed("by") + next +
            composed("tran") + listOf<InputConnection.() -> Unit>({ commitText("Tram ", 1) }) + composed("28") + next +
            listOf<InputConnection.() -> Unit>({ commitText("Rui", 1) }, { commitText(" and", 1) }) + composed(" Ana") + next + composed("Me"),
    )

    @Test
    fun aWordThatACellIsAddedInTheMiddleOfKeepsEachLetterOnce() {
        val core = LateCore(listOf(listOf("", "")))
        rule.setContent { CentraidTheme(dark = false) { NoteEditorCanvas(core.shown, {}, {}, core::hear) } }
        rule.onNodeWithTag("editor-body-0").assertIsFocused()
        val line = connection()
        CountedKeyboard.restarts = 0
        rule.runOnUiThread { line.setComposingText("Cos", 1) }
        rule.onNodeWithTag("key/below").performClick()
        rule.runOnUiThread { line.setComposingText("Cost", 1) }
        rule.waitForIdle()
        repeat(2) { rule.runOnUiThread { core.answer() } }
        rule.waitForIdle()
        rule.runOnUiThread { line.setComposingText("Costa", 1) }
        rule.waitForIdle()
        rule.runOnUiThread { line.commitText("Costas ", 1) }
        rule.waitForIdle()
        rule.runOnUiThread { line.setComposingText("Tejo", 1) }
        settle(core)
        assertEquals(listOf(listOf("Cos", ""), listOf("tas Tejo", "")), core.rows)
        assertEquals(0, CountedKeyboard.restarts)
    }

    @Test
    fun wordsComposedOverAKeyAreWrittenOnceWhereTheCoreSetTheCaret() {
        val keys = listOf(RoomNoteKeys(RoomNotePlace.ROOM_NOTE_PLACE_TEXT, listOf(noteKey("table", RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_TABLE))))
        var shown by mutableStateOf(RoomNoteEditor(selector_id = "editor", body = "It cost:\n", focused = true, keys = keys))
        rule.setContent { CentraidTheme(dark = false) { NoteEditorCanvas(shown, {}, {}, events::add) } }
        rule.onNodeWithTag("editor-body").assertIsFocused()
        val words = connection()
        rule.runOnUiThread { words.setComposingText("Bu", 1) }
        rule.onNodeWithTag("key/table").performClick()
        rule.runOnUiThread { words.setComposingText("Bus", 1) }
        rule.waitForIdle()
        rule.runOnUiThread { words.commitText("Bus ", 1) }
        rule.waitForIdle()
        val asked = events.mapNotNull { it.note_format }.single()
        assertEquals("nothing goes to the old place", 1, events.count { it.note_edit != null })
        rule.mainClock.autoAdvance = false
        rule.runOnUiThread {
            val after = partsEditor(first = "It cost:\nBu")
            shown = after.copy(keys = keys, accepted_seq = asked.seq, caret = after.parts[1].table!!.rows[0].cells[0].start)
        }
        repeat(4) { rule.mainClock.advanceTimeByFrame() }
        rule.runOnUiThread { words.setComposingText("f", 1) }
        repeat(4) { rule.mainClock.advanceTimeByFrame() }
        rule.onNodeWithTag("editor-body").assertIsFocused()
        rule.mainClock.autoAdvance = true
        rule.mainClock.advanceTimeBy(NOTE_LULL_MS + 100L)
        rule.onNodeWithTag("editor-body-1").assertIsFocused()
        val cell = connection()
        rule.runOnUiThread { cell.setComposingText("are", 1) }
        rule.waitForIdle()
        rule.runOnUiThread { cell.commitText("ares ", 1) }
        rule.waitForIdle()
        val body = events.last { it.note_edit != null }.note_edit!!.body
        assertTrue(body, body.startsWith("It cost:\nBu\n| s fares Cost |"))
    }

    @Test
    fun lettersTypedRightAfterTheTitlesNextAreTheFirstOfTheText() {
        rule.setContent { CentraidTheme(dark = false) { NoteEditorCanvas(RoomNoteEditor(selector_id = "editor"), {}, {}, events::add) } }
        rule.onNodeWithTag("editor-title").performClick()
        val line = connection()
        CountedKeyboard.restarts = 0
        rule.runOnUiThread { line.commitText("Lisbon", 1) }
        rule.waitForIdle()
        rule.runOnUiThread { line.performEditorAction(EditorInfo.IME_ACTION_NEXT) }
        for (letter in "It") {
            rule.waitForIdle()
            rule.runOnUiThread { line.commitText(letter.toString(), 1) }
        }
        rule.waitForIdle()
        assertEquals(0, CountedKeyboard.restarts)
        rule.mainClock.advanceTimeBy(NOTE_LULL_MS + 100L)
        rule.onNodeWithTag("editor-body").assertIsFocused().performTextInput(" cost")
        val edit = events.last { it.note_edit != null }.note_edit!!
        assertEquals("Lisbon" to "It cost", edit.title to edit.body)
    }

    @Test
    fun aCoreThatNeverAnswersLetsTheLettersGoAfterTwoSeconds() {
        val keys = listOf(RoomNoteKeys(RoomNotePlace.ROOM_NOTE_PLACE_TEXT, listOf(noteKey("bold", RoomNoteFormat.ROOM_NOTE_FORMAT_BOLD))))
        val editor = RoomNoteEditor(selector_id = "editor", body = "It cost", focused = true, keys = keys)
        rule.setContent { CentraidTheme(dark = false) { NoteEditorCanvas(editor, {}, {}, events::add) } }
        rule.onNodeWithTag("editor-body").assertIsFocused()
        rule.mainClock.autoAdvance = false
        rule.onNodeWithTag("key/bold").performClick()
        rule.mainClock.advanceTimeByFrame()
        rule.onNodeWithTag("editor-body").performTextInput("s")
        assertNull(events.lastOrNull { it.note_edit != null })
        rule.mainClock.advanceTimeBy(NOTE_PATIENCE_MS + 100L)
        assertEquals("It costs", events.last { it.note_edit != null }.note_edit!!.body)
    }
}
