package org.centraid.android.room.chat

import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatBanner
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatChangeState
import centraid.core.v1.RoomChatChangeStep
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatEdit
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatGreeting
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatSetup
import centraid.core.v1.RoomChatStarter
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomChatVersions
import centraid.core.v1.RoomChatWork
import centraid.core.v1.RoomChip
import java.io.File
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

class ChatModelTest {
    private val composer = RoomChatComposer(send_selector_id = "send", enabled = true, dictate_label = "Dictate")

    @Test
    fun anEmptyChatDrawsTheGreetingThenTheStarters() {
        val thread = RoomChatThread(
            greeting = RoomChatGreeting(title = "Hi"),
            starters = listOf(RoomChatStarter(title = "a")),
            composer = composer,
        )
        assertEquals(listOf(ChatBody.GREETING, ChatBody.STARTERS), chatBody(thread))
    }

    @Test
    fun aChatWithMessagesDrawsNoGreeting() {
        val thread = RoomChatThread(
            messages = listOf(RoomChatMessage(key = "1", mine = true)),
            greeting = RoomChatGreeting(title = "Hi"),
            earlier = RoomAction(selector_id = "earlier"),
        )
        assertEquals(listOf(ChatBody.EARLIER, ChatBody.MESSAGES), chatBody(thread))
    }

    @Test
    fun theFootStacksSetupBannerErrorThenComposer() {
        val thread = RoomChatThread(
            setup = RoomChatSetup(),
            banner = RoomChatBanner(title = "New"),
            composer = composer.copy(error = "Too long"),
        )
        assertEquals(listOf(ChatFoot.SETUP, ChatFoot.BANNER, ChatFoot.ERROR, ChatFoot.COMPOSER), chatFoot(thread))
        assertEquals(listOf(ChatFoot.COMPOSER), chatFoot(RoomChatThread(composer = composer)))
    }

    @Test
    fun anAnswerIsDrawnWorkFirstActionsLast() {
        val message = RoomChatMessage(
            key = "2",
            text = "Lunch at noon",
            work = RoomChatWork(label = "Looked in Calendar"),
            items = listOf(RoomChatItem(title = "Lunch")),
            reply_chips = listOf(RoomAction(selector_id = "more")),
            actions = listOf(RoomAction(selector_id = "copy")),
        )
        assertEquals(
            listOf(ChatPart.WORK, ChatPart.ANSWER, ChatPart.SOURCES, ChatPart.REPLY_CHIPS, ChatPart.ACTIONS),
            chatParts(message),
        )
    }

    @Test
    fun aStreamingAnswerWithNoTextYetStillDrawsItsPlace() {
        assertEquals(listOf(ChatPart.ANSWER), chatParts(RoomChatMessage(streaming = true)))
    }

    @Test
    fun aProposalAndAnEndedAnswerAreTheirOwnParts() {
        val message = RoomChatMessage(
            text = "Done",
            change = RoomChatChange(state = RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_PROPOSED),
            ended = RoomChatEnded(label = "Stopped"),
            chips = listOf(RoomChip(label = "Proposed")),
        )
        assertEquals(listOf(ChatPart.ANSWER, ChatPart.STATUS, ChatPart.CHANGE, ChatPart.ENDED), chatParts(message))
    }

    @Test
    fun aQuestionIsABubbleOrAFieldInPlace() {
        assertEquals(listOf(ChatPart.QUESTION), chatParts(RoomChatMessage(mine = true)))
        assertEquals(
            listOf(ChatPart.QUESTION, ChatPart.VERSIONS),
            chatParts(RoomChatMessage(mine = true, versions = RoomChatVersions(label = "2 / 2"))),
        )
        assertEquals(
            listOf(ChatPart.EDIT),
            chatParts(RoomChatMessage(mine = true, edit = RoomChatEdit(), versions = RoomChatVersions())),
        )
    }

    @Test
    fun theLongPressMenuReadsCopySelectReadAloudEditOrTryAgainShare() {
        val message = RoomChatMessage(
            text = "x",
            menu = listOf(RoomAction(label = "Try again", icon = "Refresh"), RoomAction(label = "Copy", icon = "Copy")),
            select_text_label = "Select text",
            share_label = "Share",
            read_aloud_label = "Read aloud",
            stop_reading_label = "Stop reading",
        )
        val labels = chatMenu(message, canRead = true, reading = false).map {
            when (it) {
                is ChatMenuEntry.Core -> it.action.label
                is ChatMenuEntry.SelectText -> it.label
                is ChatMenuEntry.ReadAloud -> it.label
                is ChatMenuEntry.Share -> it.label
            }
        }
        assertEquals(listOf("Copy", "Select text", "Read aloud", "Try again", "Share"), labels)
        assertTrue(chatMenu(message, canRead = false, reading = false).none { it is ChatMenuEntry.ReadAloud })
        assertEquals(
            ChatMenuEntry.ReadAloud("Stop reading", true),
            chatMenu(message, canRead = true, reading = true).filterIsInstance<ChatMenuEntry.ReadAloud>().single(),
        )
        assertTrue(chatMenu(RoomChatMessage(text = "x"), canRead = true, reading = false).isEmpty())
    }

    @Test
    fun theTrailingKeyIsSendUntilTheAnswerStreamsThenStop() {
        assertEquals(ComposerKey.SEND, composerKey(composer))
        assertEquals(ComposerKey.SEND, composerKey(composer.copy(streaming = true)))
        assertEquals(ComposerKey.STOP, composerKey(composer.copy(streaming = true, stop_selector_id = "stop")))
    }

    @Test
    fun sendIsInertUntilThereIsADraftAndChatCanAnswer() {
        assertFalse(canSend(composer, ""))
        assertFalse(canSend(composer, "  "))
        assertTrue(canSend(composer, "hi"))
        assertFalse(canSend(composer.copy(enabled = false), "hi"))
        assertTrue(canSend(composer.copy(attachments = listOf(RoomChip(label = "Photo"))), ""))
    }

    @Test
    fun theMicIsDrawnWhenRustNamesIt() {
        assertTrue(micShown(composer, canDictate = true))
        assertFalse(micShown(composer, canDictate = false))
        assertFalse(micShown(composer.copy(dictate_label = ""), canDictate = true))
    }

    @Test
    fun thePlusOffersPhotoAndVoiceOrActsOnTheOnlyOne() {
        val both = composer.copy(attach_selector_id = "attach", voice_label = "Voice chat")
        assertEquals(listOf(ChatPlus.PHOTO, ChatPlus.VOICE), plusEntries(both, canVoice = true))
        assertEquals(listOf(ChatPlus.PHOTO), plusEntries(both, canVoice = false))
        assertEquals(listOf(ChatPlus.VOICE), plusEntries(both.copy(attach_selector_id = ""), canVoice = true))
        assertEquals(listOf(ChatPlus.PHOTO), plusEntries(composer.copy(attach_label = "Add photo"), canVoice = false))
        assertTrue(plusEntries(composer, canVoice = true).isEmpty())
    }
}

@RunWith(RobolectricTestRunner::class)
class ChatPartsTest {
    @Test
    fun bothShellsDrawTheSameMessagePartsInOrder() {
        val cases = JSONArray(File("../../contracts/screens/chat-parts.json").readText())
        assertTrue(cases.length() > 0)
        for (index in 0 until cases.length()) {
            val fixture = cases.getJSONObject(index)
            val fields = fixture.getJSONArray("fields").strings().toSet()
            val message = RoomChatMessage(
                mine = "mine" in fields,
                text = if ("text" in fields) "Lunch" else "",
                streaming = "streaming" in fields,
                work = if ("work" in fields) RoomChatWork() else null,
                edit = if ("edit" in fields) RoomChatEdit() else null,
                versions = if ("versions" in fields) RoomChatVersions() else null,
                chips = if ("chips" in fields) listOf(RoomChip(label = "Truncated")) else emptyList(),
                items = if ("items" in fields) listOf(RoomChatItem()) else emptyList(),
                change = when {
                    "change" in fields -> RoomChatChange(state = RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_PROPOSED)
                    "unspecified" in fields -> RoomChatChange()
                    "dismissed" in fields -> RoomChatChange(state = RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_DISMISSED)
                    "done" in fields -> RoomChatChange(
                        state = RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_DONE,
                        steps = listOf(RoomChatChangeStep(receipt = if ("receipt" in fields) "Saved" else "")),
                    )
                    else -> null
                },
                reply_chips = if ("replyChips" in fields) listOf(RoomAction()) else emptyList(),
                ended = if ("ended" in fields) RoomChatEnded() else null,
                actions = if ("actions" in fields) listOf(RoomAction()) else emptyList(),
            )
            val actual = chatParts(message).map {
                when (it) {
                    ChatPart.EDIT -> "editField"
                    ChatPart.REPLY_CHIPS -> "replyChips"
                    else -> it.name.lowercase()
                }
            }
            assertEquals(fields.toString(), fixture.getJSONArray("parts").strings(), actual)
        }
    }

    private fun JSONArray.strings() = List(length()) { getString(it) }

    @Test
    fun aTableColumnTakesWidthByItsLongestCell() {
        val rows = listOf(listOf("Week", "Spent", "Visits"), listOf("10 – 16 Nov", "211.40 USD", "7"))
        assertEquals(listOf(13f, 12f, 8f), columnShares(rows))
    }
}
