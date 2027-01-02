package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.test.withKeysDown
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteKey
import centraid.core.v1.RoomReady
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private val UNDO = RoomNoteFormat.ROOM_NOTE_FORMAT_UNDO
private val REDO = RoomNoteFormat.ROOM_NOTE_FORMAT_REDO

private fun turn(label: String, format: RoomNoteFormat, enabled: Boolean) =
    RoomNoteKey(action = RoomAction(selector_id = "key/${label.lowercase()}", label = label, icon = label, enabled = enabled), format = format)

private fun written(title: String, body: String, seq: Long = 0L, caret: Int? = null, undo: Boolean = true, redo: Boolean = false) = RoomNoteEditor(
    selector_id = "editor", title = title, body = body, accepted_seq = seq, caret = caret,
    undo = turn("Undo", UNDO, undo), redo = turn("Redo", REDO, redo),
)

class NoteHistoryTest {
    private val events = mutableListOf<RoomCanvasEvent>()
    private val asked get() = events.mapNotNull { it.note_format }.last()

    private var keyboard = TextFieldValue()

    private fun writer(editor: RoomNoteEditor) = NoteWriter(editor, "editor").also {
        it.send = events::add
        it.give = { _, to -> keyboard = to }
    }

    private fun NoteWriter.writeTitle() {
        titleFocused(true)
        assertTrue(titled)
    }

    @Test
    fun lettersTypedRightAfterUndoComeAfterTheWordsItBroughtBack() {
        val writer = writer(written("Trip", "Buy milk"))
        writer.write(8)
        writer.focusChanged(NoteSpot(0), writer.page.kind(NoteSpot(0)), NoteSpot(0), focused = true)
        val before = writer.asked
        writer.take(NoteSpot(0), TextFieldValue("Buy milk", TextRange(8), TextRange(4, 8)))
        writer.format(UNDO)
        assertEquals("the word being composed ends", TextFieldValue(), writer.buffered(NoteSpot(0)))
        writer.take(NoteSpot(0), TextFieldValue("!", TextRange(1)))
        assertEquals("the keyboard stays until the core says where", before, writer.asked)
        assertTrue(events.none { it.note_edit != null })
        writer.answer(written("Trip", "Buy", asked.seq, caret = 3))
        assertEquals("Buy!", writer.entry.text)
        assertEquals("Buy!", events.last().note_edit!!.body)
        assertEquals(before + 1, writer.asked)
    }

    @Test
    fun aStepInTheTitleKeepsTheKeyboardThereWithWhatWasTypedMeanwhile() {
        val writer = writer(written("Trip to Rome", "Buy"))
        writer.writeTitle()
        val before = writer.asked
        writer.format(UNDO)
        writer.retitle(TextFieldValue("!", TextRange(1)))
        assertEquals("the keyboard keeps its own words", "!", writer.titleBuffer.text)
        writer.answer(written("Trip", "Buy", asked.seq))
        assertEquals("Trip!", writer.title.text)
        assertEquals("Trip!", events.last().note_edit!!.title)
        assertEquals("Buy", writer.page.body)
        assertEquals(before, writer.asked)
        writer.sought()
        writer.drewTitle()
        assertEquals("Trip!", keyboard.text)
        assertEquals("Trip!", writer.titleBuffer.text)
    }

    @Test
    fun theCaretGoesWhereTheStepWas() {
        val writer = writer(written("Trip to Rome", "Buy milk"))
        writer.write(8)
        val before = writer.asked
        writer.format(UNDO)
        writer.answer(written("Trip", "Buy milk", asked.seq))
        assertTrue(writer.titled)
        assertEquals(TextRange(4), writer.title.selection)
        assertEquals(before + 1, writer.asked)

        writer.titleFocused(true)
        writer.format(UNDO)
        writer.answer(written("Trip", "Buy", asked.seq, caret = 3))
        assertFalse(writer.titled)
        assertEquals(TextRange(3), writer.selection)
        assertEquals(before + 2, writer.asked)

        writer.format(UNDO)
        writer.answer(written("Trip", "Buy", asked.seq))
        assertEquals("nothing was left to take back", before + 2, writer.asked)
        assertEquals(0L, writer.awaited)
    }
}

@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class NoteHistoryKeysTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val events = mutableListOf<RoomCanvasEvent>()
    private val formats get() = events.mapNotNull { it.note_format }
    private var shown by mutableStateOf(written("Trip", "Buy milk"))
    private lateinit var focus: FocusManager

    private fun show() = rule.setContent {
        focus = LocalFocusManager.current
        val room = Room(
            key = "note", kind = RoomKind.ROOM_KIND_PUSHED_PAGE, header_ = RoomHeader(back = RoomBack(label = "Notes", selector_id = "back")),
            ready = RoomReady(blocks = listOf(RoomBlock(note_editor = shown))),
        )
        CentraidTheme(dark = false) { RoomView(room, onTap = {}, onChange = {}, onCanvas = events::add) }
    }

    @Test
    fun theKeysAreInTheTopBarOnlyWhileTheNoteIsWrittenIn() {
        show()
        rule.onNodeWithTag("key/undo").assertDoesNotExist()
        rule.onNodeWithTag("editor-title").performClick()
        rule.onNodeWithTag("key/undo").assertIsEnabled().assertContentDescriptionEquals("Undo")
        rule.onNodeWithTag("key/redo").assertIsNotEnabled().assertContentDescriptionEquals("Redo")

        rule.onNodeWithTag("key/undo").performClick()
        assertEquals(UNDO, formats.single().format)
        rule.onNodeWithTag("editor-title").assertIsFocused()
        rule.runOnIdle { shown = written("Trip", "Buy", formats.last().seq, caret = 3, undo = false, redo = true) }
        rule.onNodeWithTag("editor-body").assertIsFocused().performTextInput("!")
        assertEquals("Buy!", events.last { it.note_edit != null }.note_edit!!.body)
        rule.onNodeWithTag("key/undo").assertIsNotEnabled()
        rule.onNodeWithTag("key/redo").assertIsEnabled()
        rule.runOnIdle { focus.clearFocus() }
        rule.onNodeWithTag("key/undo").assertDoesNotExist()
    }

    @Test
    fun aKeyboardsOwnUndoAndRedoAskTheCore() {
        show()
        rule.onNodeWithTag("editor-title").performClick().performTextInput("s")
        fun answer() = rule.runOnIdle {
            val seq = maxOf(formats.lastOrNull()?.seq ?: 0L, events.last { it.note_edit != null }.note_edit!!.seq)
            shown = shown.copy(title = events.last { it.note_edit != null }.note_edit!!.title, accepted_seq = seq)
        }
        answer()
        val title = shown.title
        rule.onNodeWithTag("editor-title").performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Z) } }
        answer()
        rule.onNodeWithTag("editor-title").performKeyInput { withKeysDown(listOf(Key.CtrlLeft, Key.ShiftLeft)) { pressKey(Key.Z) } }
        answer()
        rule.onNodeWithTag("editor-title").performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Y) } }
        assertEquals(listOf(UNDO, REDO, REDO), formats.map { it.format })
        assertEquals("the editor's own history changes nothing", listOf(title), events.mapNotNull { it.note_edit?.title }.distinct())
    }
}
