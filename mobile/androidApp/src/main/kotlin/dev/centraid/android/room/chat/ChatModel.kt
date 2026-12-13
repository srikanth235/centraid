package dev.centraid.android.room.chat

import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatThread

internal enum class ChatBody { EARLIER, GREETING, STARTERS, MESSAGES }

internal enum class ChatFoot { SETUP, BANNER, ERROR, COMPOSER }

internal enum class ChatPart { QUESTION, EDIT, VERSIONS, WORK, ANSWER, STATUS, SOURCES, CHANGE, ENDED, REPLY_CHIPS, ACTIONS }

internal enum class ComposerKey { SEND, STOP }

internal enum class ChatPlus { PHOTO, VOICE }

/** What the canvas holds, top to bottom: the greeting and starters only on an empty chat. */
internal fun chatBody(thread: RoomChatThread): List<ChatBody> = buildList {
    if (thread.earlier != null && thread.messages.isNotEmpty()) add(ChatBody.EARLIER)
    if (thread.messages.isEmpty()) {
        if (thread.greeting != null) add(ChatBody.GREETING)
        if (thread.starters.isNotEmpty()) add(ChatBody.STARTERS)
    } else {
        add(ChatBody.MESSAGES)
    }
}

/** What sits above the canvas' foot, top to bottom; the setup card rides directly over the composer. */
internal fun chatFoot(thread: RoomChatThread): List<ChatFoot> = buildList {
    if (thread.setup != null) add(ChatFoot.SETUP)
    if (thread.banner != null) add(ChatFoot.BANNER)
    if (thread.composer?.error?.isNotEmpty() == true) add(ChatFoot.ERROR)
    if (thread.composer != null) add(ChatFoot.COMPOSER)
}

/** The parts one message is drawn from, in the order they are drawn. */
internal fun chatParts(message: RoomChatMessage): List<ChatPart> = buildList {
    if (message.mine) {
        add(if (message.edit != null) ChatPart.EDIT else ChatPart.QUESTION)
        if (message.versions != null && message.edit == null) add(ChatPart.VERSIONS)
        return@buildList
    }
    if (message.work != null) add(ChatPart.WORK)
    if (message.parts.isNotEmpty() || message.text.isNotEmpty() || message.streaming) add(ChatPart.ANSWER)
    if (message.chips.isNotEmpty()) add(ChatPart.STATUS)
    if (message.items.isNotEmpty()) add(ChatPart.SOURCES)
    if (message.change != null) add(ChatPart.CHANGE)
    if (message.ended != null) add(ChatPart.ENDED)
    if (message.reply_chips.isNotEmpty()) add(ChatPart.REPLY_CHIPS)
    if (message.actions.isNotEmpty()) add(ChatPart.ACTIONS)
}

internal sealed interface ChatMenuEntry {
    data class Core(val action: RoomAction) : ChatMenuEntry
    data class SelectText(val label: String) : ChatMenuEntry
    data class ReadAloud(val label: String, val reading: Boolean) : ChatMenuEntry
    data class Share(val label: String) : ChatMenuEntry
}

/**
 * The long-press menu: Copy, Select text, Read aloud, Edit or Try again, Share. Rust owns Copy,
 * Edit and Try again; the shell adds the three that need the phone.
 */
internal fun chatMenu(message: RoomChatMessage, canRead: Boolean, reading: Boolean): List<ChatMenuEntry> {
    if (message.menu.isEmpty()) return emptyList()
    val (copy, rest) = message.menu.partition { it.icon == COPY_ICON }
    return buildList {
        copy.forEach { add(ChatMenuEntry.Core(it)) }
        if (message.select_text_label.isNotEmpty()) add(ChatMenuEntry.SelectText(message.select_text_label))
        if (canRead && message.read_aloud_label.isNotEmpty()) {
            add(
                if (reading) ChatMenuEntry.ReadAloud(message.stop_reading_label, true)
                else ChatMenuEntry.ReadAloud(message.read_aloud_label, false),
            )
        }
        rest.forEach { add(ChatMenuEntry.Core(it)) }
        if (message.share_label.isNotEmpty()) add(ChatMenuEntry.Share(message.share_label))
    }
}

private const val COPY_ICON = "Copy"

internal fun canSend(composer: RoomChatComposer, draft: String): Boolean =
    composer.enabled && composer.send_selector_id.isNotEmpty() && (draft.isNotBlank() || composer.attachments.isNotEmpty())

/** The round key at the trailing end: Stop while streaming, else Send (faint and inert until there is something to send). */
internal fun composerKey(composer: RoomChatComposer): ComposerKey =
    if (composer.streaming && composer.stop_selector_id.isNotEmpty()) ComposerKey.STOP else ComposerKey.SEND

/** The mic is always drawn when Rust names it; it works only where the phone can listen. */
internal fun micShown(composer: RoomChatComposer): Boolean = composer.dictate_label.isNotEmpty()

/** What the `+` offers; one entry means the key does that one directly. */
internal fun plusEntries(composer: RoomChatComposer, canVoice: Boolean): List<ChatPlus> = buildList {
    if (composer.attach_selector_id.isNotEmpty() || composer.attach_label.isNotEmpty()) add(ChatPlus.PHOTO)
    if (canVoice && composer.voice_label.isNotEmpty()) add(ChatPlus.VOICE)
}
