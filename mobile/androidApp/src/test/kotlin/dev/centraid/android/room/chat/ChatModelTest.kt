package dev.centraid.android.room.chat

import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatBanner
import centraid.core.v1.RoomChatChange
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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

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
            change = RoomChatChange(),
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
        assertTrue(micShown(composer))
        assertFalse(micShown(composer.copy(dictate_label = "")))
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
