package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteKey
import centraid.core.v1.RoomNoteKeys
import centraid.core.v1.RoomNotePlace
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichPicture
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichSpanKind
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class NotePartsCanvasTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val events = mutableListOf<RoomCanvasEvent>()
    private val taps = mutableListOf<String>()

    private fun key(id: String, format: RoomNoteFormat, icon: String = "Bold", menu: List<RoomNoteKey> = emptyList(), label: String = id) =
        RoomNoteKey(action = RoomAction(selector_id = "key/$id", label = label, icon = icon, enabled = true), format = format, menu = menu)

    private val editor: RoomNoteEditor = partsEditor().let { page ->
        val (_, table, _, code) = page.parts
        fun line(at: Int, text: String) = RoomRichLine(source_line = at, spans = listOf(RoomRichSpan(text = text)))
        page.copy(
            rich = listOf(
                line(0, "It cost:"),
                RoomRichLine(kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_BLANK, source_line = 1),
                RoomRichLine(kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_TABLE, source_line = 2, table = table.table),
                RoomRichLine(kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_BLANK, source_line = 5),
                line(6, "Then"),
                RoomRichLine(kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_BLANK, source_line = 7),
                RoomRichLine(
                    kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_CODE, source_line = 8,
                    code = code.code!!.copy(copy = RoomAction(selector_id = "code/copy", label = "Copy", icon = "Copy", enabled = true)),
                ),
                RoomRichLine(kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_BLANK, source_line = 11),
                line(12, "Bye"),
            ),
            keys = listOf(
                RoomNoteKeys(RoomNotePlace.ROOM_NOTE_PLACE_TEXT, listOf(key("checklist", RoomNoteFormat.ROOM_NOTE_FORMAT_CHECKLIST))),
                RoomNoteKeys(
                    RoomNotePlace.ROOM_NOTE_PLACE_TABLE,
                    listOf(
                        key("row", RoomNoteFormat.ROOM_NOTE_FORMAT_UNSPECIFIED, icon = "", label = "Row",
                            menu = listOf(key("row-below", RoomNoteFormat.ROOM_NOTE_FORMAT_ROW_BELOW, "RowBelow", label = "Add row below"))),
                    ),
                ),
                RoomNoteKeys(RoomNotePlace.ROOM_NOTE_PLACE_CODE, listOf(key("outdent", RoomNoteFormat.ROOM_NOTE_FORMAT_OUTDENT, "IndentLess"))),
            ),
        )
    }

    private var shown by mutableStateOf(editor)

    private fun show(editor: RoomNoteEditor = this.editor) {
        shown = editor
        rule.setContent { CentraidTheme(dark = false) { NoteEditorCanvas(shown, taps::add, {}, events::add) } }
    }

    @Test
    fun aTapOnACellWritesThereAndTheKeysAreTheTables() {
        show()
        rule.onNodeWithTag("key/checklist").assertExists()
        rule.onNodeWithText("Bus", useUnmergedTree = true).performTouchInput { click(centerRight) }
        rule.onNodeWithTag("editor-body-1").assertIsFocused().performTextInput(" pass")
        val edit = events.mapNotNull { it.note_edit }.last()
        assertEquals(editor.body.replace("| Bus |", "| Bus pass |"), edit.body)
        assertEquals(edit.body.indexOf("Bus pass") + "Bus pass".length, edit.caret)

        rule.onNodeWithTag("key/checklist").assertDoesNotExist()
        rule.onNodeWithTag("key/row").performClick()
        rule.onNodeWithTag("key/row-below").performClick()
        val format = events.mapNotNull { it.note_format }.last()
        assertEquals(RoomNoteFormat.ROOM_NOTE_FORMAT_ROW_BELOW, format.format)
        assertEquals(edit.caret, format.start)
        assertEquals("a key follows the words it acts on", edit.seq + 1, format.seq)

        rule.runOnIdle { shown = shown.copy(accepted_seq = format.seq, caret = editor.parts[1].table!!.rows[1].cells[0].end) }
        rule.onNodeWithTag("editor-body-1").performImeAction()
        assertEquals(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL, events.mapNotNull { it.note_format }.last().format)
    }

    @Test
    fun anotherCellTakesTheKeyboardAndIsSpokenWithItsHeading() {
        show()
        rule.onNodeWithText("Bus", useUnmergedTree = true).performTouchInput { click(center) }
        rule.onNodeWithContentDescription("Paid by, Me").performTouchInput { click(center) }
        rule.onNode(hasTestTag("editor-body-1") and hasContentDescription("Paid by")).assertIsFocused().performTextInput("+")
        assertTrue(events.mapNotNull { it.note_edit }.last().body.let { "| Bus |" in it && "+" in it.substringAfter("Bus") })
    }

    @Test
    fun aTableJustInsertedTakesTheKeyboardFromTheWords() {
        val first = "It cost:\n"
        val insert = key("table", RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_TABLE)
        val keys = listOf(RoomNoteKeys(RoomNotePlace.ROOM_NOTE_PLACE_TEXT, listOf(insert)))
        val words = RoomNoteEditor(selector_id = "editor", body = first, focused = true, keys = keys)
        show(words)
        rule.onNodeWithTag("editor-body").assertIsFocused()
        rule.onNodeWithTag("key/table").performClick()
        val asked = events.mapNotNull { it.note_format }.single()
        rule.runOnIdle {
            val cell = editor.parts[1].table!!.rows[0].cells[0]
            shown = editor.copy(keys = keys, accepted_seq = asked.seq, caret = cell.start)
        }
        rule.onNodeWithTag("editor-body-1").assertIsFocused().performTextInput("+")
        assertTrue("| +Cost |" in events.mapNotNull { it.note_edit }.last().body)
    }

    @Test
    fun codeAndTheWordsAfterItAreWrittenWhereTheyStand() {
        show()
        rule.onNodeWithTag("code/copy").performClick()
        assertEquals(listOf("code/copy"), taps)
        rule.onNodeWithText("cd ~").performTouchInput { click(Offset(width - 1f, centerY)) }
        rule.onNodeWithTag("editor-body-3").assertIsFocused().performTextInput("/Pictures")
        assertEquals(editor.body.replace("cd ~", "cd ~/Pictures"), events.mapNotNull { it.note_edit }.last().body)
        rule.onNodeWithTag("key/outdent").assertExists()
        rule.onNodeWithTag("editor-body-4").performClick().performTextInput("e")
        assertTrue(events.mapNotNull { it.note_edit }.last().body.startsWith(editor.body.replace("cd ~", "cd ~/Pictures").substringBefore("Bye")))
    }

    @Test
    fun aWebLinkOpensOnATapAndItsMenuOnAHold() {
        val menu = RoomMenu(title = "https://www.cp.pt/", sections = listOf(RoomMenuSection(items = listOf(RoomMenuItem(selector_id = "web/copy", label = "Copy link", enabled = true)))))
        val line = RoomRichLine(
            spans = listOf(
                RoomRichSpan(text = "The "),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_WEB, text = "train times", url = "https://www.cp.pt/", selector_id = "web/open", menu = menu),
                RoomRichSpan(text = " change"),
            ),
        )
        show(RoomNoteEditor(selector_id = "editor", body = "The [train times](https://www.cp.pt/) change", rich = listOf(line)))
        val words = rule.onNodeWithText("The train times", substring = true, useUnmergedTree = true)
        val link = with(rule.density) { Offset(60f * density, 8f * density) }
        words.performTouchInput { click(link) }
        assertEquals(listOf("web/open"), taps)
        words.performTouchInput { longClick(link) }
        rule.onNodeWithText("https://www.cp.pt/").assertExists()
        rule.onNodeWithTag("web/copy").performClick()
        assertEquals(listOf("web/open", "web/copy"), taps)
        rule.onNodeWithTag("editor-rendered").assertExists()
    }

    @Test
    fun aPictureOpensOnATapAndKeepsItsPlaceWhenItsFileIsGone() {
        val menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(RoomMenuItem(selector_id = "picture/remove", label = "Remove from note", enabled = true)))))
        var picture by mutableStateOf(RoomRichPicture(media = RoomMedia(selector_id = "picture/open"), caption = "The view", menu = menu))
        rule.setContent { CentraidTheme(dark = false) { RichPicture(picture, taps::add) } }
        rule.onNodeWithContentDescription("The view").performClick()
        assertEquals(listOf("picture/open"), taps)
        rule.onNodeWithContentDescription("The view").performTouchInput { longClick() }
        rule.onNodeWithTag("picture/remove").performClick()
        assertEquals(listOf("picture/open", "picture/remove"), taps)
        rule.runOnIdle { picture = picture.copy(media = RoomMedia()) }
        rule.onNodeWithTag("rich-picture-gone").performClick()
        rule.onNodeWithTag("picture/remove").assertExists()
    }
}
