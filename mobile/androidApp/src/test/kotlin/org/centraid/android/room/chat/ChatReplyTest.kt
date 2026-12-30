package org.centraid.android.room.chat

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performFirstLinkClick
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatPart
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomChatSource
import centraid.core.v1.RoomInitials
import centraid.core.v1.RoomRichLine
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

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class ChatReplyTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private val env = ChatEnv(taps::add, {}, ChatReader(), false)

    private fun action(id: String, label: String, icon: String = "") = RoomAction(selector_id = id, label = label, icon = icon, enabled = true)

    private fun said(text: String) = RoomRichLine(spans = listOf(RoomRichSpan(text = text)))

    private fun show(message: RoomChatMessage) = rule.setContent { CentraidTheme(dark = false) { ChatMessageView(message, env) } }

    private fun show(reply: RoomChatReply) = show(RoomChatMessage(key = "a", text = "Answer", reply = reply))

    private fun tap(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().performClick()

    @Test
    fun theSentenceIsReadWholeAndANameInItOpensTheThing() {
        show(
            RoomChatReply(
                lead = RoomRichLine(
                    spans = listOf(
                        RoomRichSpan(text = "Lunch with Ana", kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_LINK, hue_key = "calendar", selector_id = "open/ana"),
                        RoomRichSpan(text = " is today, 11:15 to 12:30 at Café Lume."),
                    ),
                ),
                buttons = listOf(action("directions", "Directions", "MapPin"), action("remind", "Remind me", "Bell")),
            ),
        )
        rule.onNodeWithTag("chat-lead").assertTextEquals("Lunch with Ana is today, 11:15 to 12:30 at Café Lume.")
        rule.onNodeWithTag("chat-lead").performFirstLinkClick()
        tap("directions")
        tap("remind")
        assertEquals(listOf("open/ana", "directions", "remind"), taps)
    }

    @Test
    fun aButtonThatNarrowsTheAnswerIsReadAsChosenAndIsAsTallAsAFinger() {
        show(RoomChatReply(lead = said("You spent ₹6,870."), buttons = listOf(action("back", "Eating out", "X").copy(primary = true), action("home", "Remind me"))))
        rule.onNodeWithTag("back").assertIsSelected().assertTouchHeightIsEqualTo(48.dp)
        rule.onNodeWithTag("home").assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.Selected)).assertTouchHeightIsEqualTo(48.dp)
        tap("back")
        assertEquals(listOf("back"), taps)
    }

    @Test
    fun whereItIsFromOpensThePageAndWhereItLookedOnlySays() {
        show(RoomChatReply(lead = said("You slept 7 h 12."), source = RoomChatSource(app_key = "health", text = "Sleep, 29 October to 4 November", selector_id = "sleep")))
        rule.onNodeWithTag("sleep").assertHasClickAction().assertTextEquals("Sleep, 29 October to 4 November").assertTouchHeightIsEqualTo(48.dp)
        tap("sleep")
        assertEquals(listOf("sleep"), taps)
    }

    @Test
    fun whereItLookedIsNotAKey() {
        show(RoomChatReply(lead = said("I found nothing about a plumber."), source = RoomChatSource(text = "Looked in People, Calendar and Notes")))
        rule.onNodeWithTag("chat-source").assertHasNoClickAction().assertTextEquals("Looked in People, Calendar and Notes")
    }

    @Test
    fun theFaceStandsBeforeTheSentenceAboutThatPerson() {
        show(RoomChatReply(lead = said("Ravi Kumar turns 41 on Thursday."), face = RoomInitials(text = "RK", hue_key = "people", round = true)))
        val words = rule.onNodeWithTag("chat-lead").fetchSemanticsNode().boundsInRoot
        assertTrue(words.left > with(rule.density) { 56.dp.toPx() })
        rule.onNodeWithTag("chat-lead").assertTextEquals("Ravi Kumar turns 41 on Thursday.")
    }

    @Test
    fun whileItLooksOneLineSaysWhere() {
        show(RoomChatMessage(key = "a", streaming = true, looking = "Looking in Money…"))
        rule.onNodeWithTag("chat-looking").assertTextEquals("Looking in Money…")
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
        rule.onNodeWithTag("chat-talk").assertDoesNotExist()
    }

    @Test
    fun itsOwnWordsCarryTheNoteAndTheCodeCanBeCopied() {
        show(
            RoomChatMessage(
                key = "a", text = "Two commands:",
                parts = listOf(
                    RoomChatPart(prose = listOf(said("Two commands:"))),
                    RoomChatPart(code = "git switch main\ngit pull", copy_code = action("copy/code", "Copy", "Copy")),
                ),
                reply = RoomChatReply(note = "A general answer, not from your things. It can be wrong.", buttons = listOf(action("save", "Save as a note"))),
            ),
        )
        rule.onNodeWithTag("chat-talk").assertTextEquals("Two commands:", "git switch main\ngit pull")
        rule.onNodeWithTag("copy/code").assertTouchHeightIsEqualTo(48.dp)
        rule.onNodeWithText("A general answer, not from your things. It can be wrong.").assertIsDisplayed()
        tap("copy/code")
        tap("save")
        assertEquals(listOf("copy/code", "save"), taps)
    }

    @Test
    fun wordsStillArrivingAreNotReadUntilTheyAreAllHere() {
        show(RoomChatMessage(key = "a", text = "Lemon rice", streaming = true, parts = listOf(RoomChatPart(prose = listOf(said("Lemon rice"))))))
        rule.onNodeWithTag("chat-talk").assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.HideFromAccessibility))
    }

    @Test
    fun anAnswerThatDidNotFinishOffersToTryAgainAndAStoppedOneOnlySaysSo() {
        val failed = RoomChatMessage(key = "a", ended = RoomChatEnded("Didn't finish.", failed = true, retry = action("retry", "Try again", "Refresh")))
        val stopped = RoomChatMessage(key = "b", ended = RoomChatEnded("Stopped"))
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    ChatMessageView(failed, env)
                    ChatMessageView(stopped, env)
                }
            }
        }
        rule.onNodeWithText("Didn't finish.").assertIsDisplayed()
        rule.onNodeWithText("Stopped").assertIsDisplayed()
        rule.onNodeWithTag("retry").assert(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button))
        tap("retry")
        assertEquals(listOf("retry"), taps)
    }
}
