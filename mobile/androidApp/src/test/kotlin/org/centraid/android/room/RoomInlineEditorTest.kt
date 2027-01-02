package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import centraid.core.v1.Room
import centraid.core.v1.RoomAutosave
import centraid.core.v1.RoomAutosavePhase
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomField
import centraid.core.v1.RoomHero
import centraid.core.v1.RoomInlineText
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import org.centraid.android.theme.CentraidTheme
import org.centraid.android.kit.KitType
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "en-rUS-w411dp-h891dp-xhdpi", sdk = [34])
class RoomInlineEditorTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val changes = mutableListOf<RoomChange>()
    private val taps = mutableListOf<String>()

    private fun edit(name: String, value: String, prose: Boolean = false, seq: Long = 0) = RoomInlineText(
        field_ = RoomField(
            selector_id = name,
            label = name,
            hint = "Add $name",
            text = RoomText(
                kind = if (prose) RoomTextKind.ROOM_TEXT_KIND_PARAGRAPH else RoomTextKind.ROOM_TEXT_KIND_LINE,
                value_ = value,
                accepted_seq = seq,
            ),
        ),
        finish_selector_id = "$name/finish",
        autosave_selector_id = if (prose) "$name/save" else "",
        autosave = if (prose) RoomAutosave() else null,
    )

    private val title = edit("title", "Parcel", seq = 9L)
    private val notes = mutableStateOf(edit("notes", "Packing", prose = true))
    private val priority = RoomFact(label = "Priority", value_ = "High", open_selector_id = "priority")
    private val extra = mutableStateOf<RoomFact?>(null)

    private fun show(add: Boolean = false) {
        rule.setContent {
            CentraidTheme(dark = false) {
                val hero = RoomHero(
                    title = "Parcel",
                    leading = true,
                    starred = "Starred",
                    title_edit = title,
                    body_edit = if (add) null else notes.value,
                )
                val last = if (add) RoomFact(label = "Add notes", edit = edit("notes", "", prose = true)) else extra.value
                val facts = RoomFacts(facts = listOfNotNull(priority, last), inline_ = true)
                RoomView(
                    room = Room(
                        key = "detail",
                        kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                        ready = RoomReady(blocks = listOf(RoomBlock(hero = hero), RoomBlock(facts = facts))),
                    ),
                    onTap = taps::add,
                    onChange = changes::add,
                )
            }
        }
    }

    @Test
    fun titleDoneForwardsOneChangeAndFinishesOnce() {
        show()
        rule.onNodeWithTag("title").assertHeightIsAtLeast(48.dp).performClick()
        rule.onNodeWithTag("title-input").assertIsFocused().performTextReplacement("Ship")
        rule.onNodeWithTag("title-input").performImeAction()
        assertEquals(listOf(RoomChange(selector_id = "title", seq = 10, text = "Ship")), changes)
        assertEquals(listOf("title/finish"), taps)
        rule.onNodeWithTag("title-input").assertDoesNotExist()
    }

    @Test
    fun typingWaitsForAPauseAndKeepsFocusAcrossOlderResponses() {
        show()
        rule.onNodeWithTag("notes").performClick()
        val input = rule.onNodeWithTag("notes-input")
        input.assertIsFocused()
        rule.mainClock.autoAdvance = false
        try {
            input.performTextReplacement("Keep")
            rule.mainClock.advanceTimeBy(240)
            input.performTextInput(" me")
            rule.mainClock.advanceTimeBy(250)
            assertTrue(taps.isEmpty())
            rule.mainClock.advanceTimeBy(200)
        } finally {
            rule.mainClock.autoAdvance = true
        }
        rule.waitForIdle()
        assertEquals(listOf("notes/save"), taps)
        rule.runOnIdle {
            notes.value = edit("notes", "Keep", prose = true, seq = 1L).copy(autosave = RoomAutosave(label = "Saved"))
        }
        rule.onNodeWithText("Saved").assertDoesNotExist()
        input.assertIsFocused().assertTextEquals("Keep me")
        rule.runOnIdle {
            notes.value = edit("notes", "Keep me", prose = true, seq = 2L).copy(autosave = RoomAutosave(label = "Saved"))
        }
        rule.onNodeWithText("Saved").assertIsDisplayed()
        input.assertIsFocused().assertTextEquals("Keep me")
        assertEquals(listOf(1L, 2L), changes.map { it.seq })
    }

    @Test
    fun pickingALateMentionResavesWithoutANewKeystroke() {
        show()
        rule.onNodeWithTag("notes").performClick()
        val input = rule.onNodeWithTag("notes-input")
        input.performTextReplacement("@Qui")
        rule.mainClock.advanceTimeBy(500)
        rule.waitForIdle()
        assertEquals(listOf("notes/save"), taps)

        fun publish(value: String, revision: Long, phase: RoomAutosavePhase) = rule.runOnIdle {
            val model = edit("notes", value, prose = true, seq = 1L)
            val field = requireNotNull(model.field_)
            notes.value = model.copy(
                field_ = field.copy(text = requireNotNull(field.text).copy(rev = revision)),
                autosave = RoomAutosave(phase = phase),
            )
        }
        publish("@Qui", 1, RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_SAVED)
        rule.waitForIdle()
        rule.mainClock.advanceTimeBy(500)
        rule.waitForIdle()
        assertEquals(listOf("notes/save"), taps)
        publish("[[Quill]]", 2, RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_DIRTY)
        rule.waitForIdle()
        rule.mainClock.advanceTimeBy(500)
        input.assertIsFocused().assertTextEquals("[[Quill]]")
        assertEquals(listOf("notes/save", "notes/save"), taps)
        publish("[[Quill]]", 2, RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_SAVED)
        rule.waitForIdle()
        rule.mainClock.advanceTimeBy(500)
        rule.waitForIdle()
        assertEquals(2, taps.size)
        assertEquals(1, changes.size)
    }

    @Test
    fun emptyProseOffersAddAndTapAwayFlushesBeforeTheNextAction() {
        show(add = true)
        rule.onNodeWithText("Add notes").assertHasClickAction().performClick()
        rule.onNodeWithTag("notes-input").assertIsFocused().performTextInput("Keep this")
        rule.onNodeWithTag("priority").performClick()
        rule.mainClock.advanceTimeBy(520)
        assertEquals(listOf("notes/finish", "priority"), taps)
        assertEquals("Keep this", changes.single().text)
    }

    @Test
    fun savingAtTheBottomOfAViewportRevealsTheStatusWithoutLosingFocus() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.height(220.dp).testTag("viewport").verticalScroll(rememberScrollState())) {
                    Spacer(Modifier.height(164.dp))
                    RoomInlineEditor(notes.value, "Packing", KitType.Row, taps::add, changes::add, inCard = true)
                    Spacer(Modifier.height(140.dp))
                }
            }
        }
        rule.onNodeWithTag("notes").performClick()
        val input = rule.onNodeWithTag("notes-input")
        input.performTextReplacement("Packing list")
        rule.runOnIdle {
            notes.value = edit("notes", "Packing list", prose = true, seq = 1).copy(
                autosave = RoomAutosave(label = "Saved"),
            )
        }
        rule.waitForIdle()
        rule.mainClock.advanceTimeBy(900)
        input.assertIsFocused()
        val bottom = rule.onNodeWithTag("viewport").getUnclippedBoundsInRoot().bottom
        val status = rule.onNodeWithTag("form-autosave").getUnclippedBoundsInRoot()
        assertTrue("Save feedback ends at ${status.bottom} in a viewport ending at $bottom", status.bottom <= bottom)
    }

    @Test
    fun openingProseKeepsTheAccessibilityAnchorWhileTheEditorTakesInputFocus() {
        show()
        val button = rule.onNodeWithTag("notes")
        val before = button.fetchSemanticsNode().id
        button.performClick()
        val input = rule.onNodeWithTag("notes-input", useUnmergedTree = true).assertIsFocused()
        val ancestors = generateSequence(input.fetchSemanticsNode()) { it.parent }
        assertTrue("The focused paragraph was removed from the accessibility tree", ancestors.any { it.id == before })
        input.performTextInput("!")
        assertEquals("Packing!", changes.single().text)
    }

    @Test
    fun anUnsetFactShowsItsFallbackOnlyUntilEditingBegins() {
        extra.value = RoomFact(label = "Nickname", value_ = "Not set", edit = edit("nickname", ""))
        show()
        rule.onNodeWithText("Not set", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithTag("nickname").assertHeightIsAtLeast(48.dp).performClick()
        rule.onNodeWithText("Not set", useUnmergedTree = true).assertDoesNotExist()
        val input = rule.onNodeWithTag("nickname-input")
        input.assertIsFocused().assertTextEquals("").performTextInput("Kit")
        input.performImeAction()
        assertEquals("Kit", changes.single().text)
        assertEquals(listOf("nickname/finish"), taps)
    }

    @Test
    fun factAndTitleShareFocusAndBackFinishesTheActiveField() {
        extra.value = RoomFact(label = "Nickname", value_ = "Kit", edit = edit("nickname", "Kit"))
        show()
        rule.onNodeWithTag("nickname").assertHeightIsAtLeast(48.dp).performClick()
        rule.onNodeWithTag("nickname-input").assertIsFocused().performTextReplacement("Kitty")
        rule.onNodeWithTag("title").performClick()
        rule.onNodeWithTag("title-input").assertIsFocused().performTextReplacement("Post")
        rule.runOnIdle { rule.activity.onBackPressedDispatcher.onBackPressed() }
        rule.waitForIdle()
        assertEquals(listOf("nickname/finish", "title/finish"), taps)
    }

    @Test
    fun pausingFlushesPendingProseOnceAndCancelsTheDebounce() {
        show()
        rule.onNodeWithTag("notes").performClick()
        rule.onNodeWithTag("notes-input").performTextReplacement("Before leaving")
        rule.activityRule.scenario.moveToState(Lifecycle.State.STARTED)
        rule.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        rule.mainClock.advanceTimeBy(600)
        rule.waitForIdle()
        assertEquals(listOf("notes/finish"), taps)
        assertEquals("Before leaving", changes.single().text)
    }

    @Test
    fun acceptedEchoLeavesTheInsertionPointInTheMiddleOfAParagraph() {
        show()
        rule.onNodeWithTag("notes").performClick()
        val input = rule.onNodeWithTag("notes-input")
        input.performTextReplacement("Keep me")
        input.performTextInputSelection(TextRange(5))
        rule.runOnIdle {
            notes.value = edit("notes", "Keep me", prose = true, seq = 1L).copy(autosave = RoomAutosave(label = "Saved"))
        }
        input.assertIsFocused().performTextInput("with ")
        input.assertTextEquals("Keep with me")
    }

    @Test
    fun editingFinishesOnceEvenWhenDoneAndBlurBothArrive() {
        val editing = InlineEditing()
        val old = InlineEditing.Session("title", KitType.Hero) { taps += "old" }
        val next = InlineEditing.Session("body", KitType.Row) { taps += "next" }
        editing.begin(old)
        editing.begin(next)
        editing.finish(old)
        assertEquals(next, editing.active)
        editing.finish(next)
        editing.finish(next)
        assertEquals(listOf("old", "next"), taps)
    }

    @Test
    fun characterLimitMatchesCoreForEmojiAndNonLatinText() {
        val state = RoomTextState("")
        assertEquals("水🪴" to 1L, state.onEdit("水🪴A", maxChars = 2))
        assertEquals("🪴🌷" to 2L, state.onEdit("🪴🌷", maxChars = 2))
    }

    @Test
    fun refusedWordsRemainVisibleAndExposeTheProvidedRetry() {
        notes.value = edit("notes", "Unsaved words", true).copy(
            autosave = RoomAutosave(refused = true, label = "Not saved", reload_label = "Try again", reload_selector_id = "retry"),
        )
        show()
        rule.onNodeWithText("Unsaved words").assertIsDisplayed()
        rule.onNodeWithText("Not saved").assertIsDisplayed()
        rule.onNodeWithText("Try again").performClick()
        assertEquals(listOf("retry"), taps)
        assertTrue(changes.isEmpty())
    }
}
