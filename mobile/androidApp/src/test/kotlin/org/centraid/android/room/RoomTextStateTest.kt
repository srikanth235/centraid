package org.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomField
import centraid.core.v1.RoomSearch
import centraid.core.v1.RoomText
import org.centraid.android.room.chat.ChatComposerBar
import org.centraid.android.room.chat.rememberChatDraft
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RoomTextStateTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val heard = mutableListOf<Pair<Long, String?>>()
    private val sent = mutableListOf<Pair<String, Long>>()
    private val typing = RoomTyping { selector, _, seq -> sent += selector to seq }

    private fun hear(change: RoomChange) {
        heard += change.seq to change.text
    }

    @Test
    fun aSearchDrawnAgainKeepsTheLettersOnTheirWay() {
        var search by mutableStateOf(RoomSearch(open_ = true, selector_id = "search/input/1"))
        var drawing by mutableIntStateOf(0)
        rule.setContent {
            CompositionLocalProvider(LocalRoomTyping provides typing) {
                key(drawing) { RoomSearchSlot(search, {}, ::hear) }
            }
        }
        val field = rule.onNodeWithTag("search/input/1")
        listOf("c", "o", "f").forEach { field.performTextInput(it) }
        search = search.copy(term = "cof", accepted_seq = 3)
        rule.waitForIdle()
        listOf("e", "e").forEach { field.performTextInput(it) }
        assertEquals(listOf(1L to "c", 2L to "co", 3L to "cof", 4L to "cofe", 5L to "cofee"), heard)

        drawing += 1
        rule.waitForIdle()
        field.assertTextEquals("cofee")
        assertEquals("the page may have dropped it", 6L to "cofee", heard.last())
        heard.drop(3).toList().forEach { (seq, text) ->
            search = search.copy(term = text.orEmpty(), accepted_seq = seq)
            rule.waitForIdle()
            field.assertTextEquals("cofee")
        }
        assertEquals(6, heard.size)
    }

    @Test
    fun returningToResultsKeepsTheKeyboardClosedAndTheCaretAfterTheQuery() {
        val search = RoomSearch(open_ = true, selector_id = "search/input/1", term = "Lisbon", accepted_seq = 6)
        rule.setContent { RoomSearchSlot(search, {}, ::hear) }
        val field = rule.onNodeWithTag("search/input/1")
        field.assertIsNotFocused()
        field.performTextInput("X")
        field.assertTextEquals("LisbonX")
        assertEquals(7L to "LisbonX", heard.last())
    }

    @Test
    fun aSentQuestionLeavesTheFieldAndStaysOut() {
        var composer by mutableStateOf(
            RoomChatComposer(enabled = true, text_selector_id = "chat/text", send_selector_id = "chat/send"),
        )
        fun answer(text: String, seq: Long) {
            composer = composer.copy(draft = RoomText(value_ = text, accepted_seq = seq))
            rule.waitForIdle()
        }
        rule.setContent {
            CompositionLocalProvider(LocalRoomTyping provides typing) {
                val draft = rememberChatDraft(composer, {}, ::hear)
                ChatComposerBar(composer, draft, canDictate = false, canVoice = false, onTap = {}, onDictate = {}, onVoice = {})
            }
        }
        val field = rule.onNodeWithTag("chat-field")
        field.performTextInput("Lunch?")
        rule.onNodeWithTag("chat-send").performClick()
        assertEquals(listOf("chat/send" to 2L), sent)
        field.assertTextEquals("")

        answer("Lunch?", 1)
        field.assertTextEquals("")
        field.performTextInput("A")
        answer("", 2)
        field.assertTextEquals("A")
        assertEquals(listOf(1L to "Lunch?", 3L to "A"), heard)

        rule.onNodeWithTag("chat-send").performClick()
        answer("A", 4)
        assertEquals(listOf("chat/send" to 2L, "chat/send" to 4L), sent)
        field.assertTextEquals("A")
    }

    @Test
    fun anEntryAddedWithReturnLeavesTheField() {
        val text = RoomText(submit_selector_id = "add")
        rule.setContent {
            CompositionLocalProvider(LocalRoomTyping provides typing) {
                RoomTextField(RoomField(selector_id = "field/new", text = text), text, ::hear, {})
            }
        }
        val field = rule.onNodeWithTag("field/new-input")
        field.performTextInput("Milk")
        field.performImeAction()
        rule.waitForIdle()
        assertEquals(listOf("add" to 2L), sent)
        field.assertTextEquals("")
    }

    @Test
    fun editIncrementsSeqAndSuppressesNoOp() {
        val state = RoomTextState("hello", initialRev = 1L)
        assertNull(state.onEdit("hello"))
        assertEquals(1L, state.seq)

        val first = state.onEdit("hello!")
        assertEquals("hello!" to 2L, first)
        assertEquals("hello!", state.value)
        assertEquals(2L, state.seq)
    }

    @Test
    fun staleRustEchoDoesNotOverwriteNewerLocalEdit() {
        val state = RoomTextState("a", initialRev = 0L)
        assertEquals("ab" to 1L, state.onEdit("ab"))
        assertEquals("abc" to 2L, state.onEdit("abc"))

        assertFalse(state.onRustUpdate("ab", acceptedSeq = 1L))
        assertEquals("abc", state.value)
    }

    @Test
    fun rustUpdateAtOrAboveLastSentSeqIsAdoptedWhenDifferent() {
        val state = RoomTextState("a", initialRev = 0L)
        assertEquals("ab" to 1L, state.onEdit("ab"))

        assertFalse(state.onRustUpdate("ab", acceptedSeq = 1L))
        assertTrue(state.onRustUpdate("cleared", acceptedSeq = 2L))
        assertEquals("cleared", state.value)
        assertEquals(2L, state.seq)
    }

    @Test
    fun maxCharsBoundsCommittedText() {
        val state = RoomTextState("", initialRev = 0L)
        val edit = state.onEdit("abcdef", maxChars = 4)
        assertEquals("abcd" to 1L, edit)
        assertEquals("abcd", state.value)
    }

    @Test
    fun composingImeTextIsEmittedBeforeItIsCommitted() {
        val state = RoomTextState("", initialRev = 0L)

        val edit = state.onIncoming(
            TextFieldValue(text = "Milk", selection = TextRange(4), composition = TextRange(0, 4)),
        )

        assertEquals("Milk" to 1L, edit)
    }

    @Test
    fun aFieldComposedAgainMidTypingKeepsTheNewerText() {
        val field = typing.field("quick", "", 0L)
        field.onEdit("Friday")
        field.onEdit("Friday 1pm")

        val again = typing.field("quick", "Friday", 1L)
        assertEquals("Friday 1pm", again.value)
        assertEquals("Friday 1pm!" to 3L, again.onEdit("Friday 1pm!"))
        assertEquals("", typing.field("quick", "", 3L).value)
    }
}
