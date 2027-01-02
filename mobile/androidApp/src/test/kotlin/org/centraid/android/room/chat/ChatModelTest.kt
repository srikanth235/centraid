package org.centraid.android.room.chat

import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatBanner
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatEdit
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatFace
import centraid.core.v1.RoomChatGraph
import centraid.core.v1.RoomChatGreeting
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatPart
import centraid.core.v1.RoomChatPhotos
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomChatSetup
import centraid.core.v1.RoomChatSource
import centraid.core.v1.RoomChatStarter
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomChatVersions
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRow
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
    fun theKeyToTheLatestStandsOnlyOverMoreThanAThirdOfAPage() {
        assertFalse(offersLatest(hidden = 200, viewport = 600))
        assertTrue(offersLatest(hidden = 201, viewport = 600))
        assertFalse(offersLatest(hidden = 100, viewport = 0))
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
    fun anAnswerThatHasSaidNothingYetStillHasItsPlace() {
        assertEquals(listOf(ChatPart.TALK), chatParts(RoomChatMessage(streaming = true)))
        assertEquals(listOf(ChatPart.LOOKING), chatParts(RoomChatMessage(streaming = true, looking = "Looking in Money…")))
        assertTrue(chatParts(RoomChatMessage(reply = RoomChatReply())).isEmpty())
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
        val labels = chatMenu(message, canRead = true, reading = false).map { it.label }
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
                streaming = "streaming" in fields,
                looking = if ("looking" in fields) "Looking in Money…" else "",
                parts = if ("parts" in fields) listOf(RoomChatPart()) else emptyList(),
                edit = if ("edit" in fields) RoomChatEdit() else null,
                versions = if ("versions" in fields) RoomChatVersions() else null,
                chips = if ("chips" in fields) listOf(RoomChip(label = "Truncated")) else emptyList(),
                items = if ("items" in fields) listOf(RoomChatItem()) else emptyList(),
                change = if ("change" in fields) RoomChatChange() else null,
                ended = if ("ended" in fields) RoomChatEnded() else null,
                reply = RoomChatReply(
                    lead = if ("lead" in fields) RoomRichLine() else null,
                    graph = if ("graph" in fields) RoomChatGraph() else null,
                    rows = if ("rows" in fields) listOf(RoomRow()) else emptyList(),
                    photos = if ("photos" in fields) RoomChatPhotos() else null,
                    faces = if ("faces" in fields) listOf(RoomChatFace()) else emptyList(),
                    more = if ("more" in fields) RoomAction() else null,
                    add = if ("add" in fields) RoomAction() else null,
                    source = if ("source" in fields) RoomChatSource() else null,
                    note = if ("note" in fields) "A general answer" else "",
                    buttons = if ("buttons" in fields) listOf(RoomAction()) else emptyList(),
                ),
            )
            val actual = chatParts(message).map { if (it == ChatPart.EDIT) "editField" else it.name.lowercase() }
            assertEquals(fields.toString(), fixture.getJSONArray("parts").strings(), actual)
        }
    }

    private fun JSONArray.strings() = List(length()) { getString(it) }
}
