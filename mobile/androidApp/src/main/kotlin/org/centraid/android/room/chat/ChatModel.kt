package org.centraid.android.room.chat

import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatChangeRow
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatThread

internal enum class ChatBody { EARLIER, GREETING, STARTERS, MESSAGES }

internal enum class ChatFoot { SETUP, BANNER, ERROR, COMPOSER }

internal enum class ChatPart {
    QUESTION, EDIT, VERSIONS,
    LOOKING, TALK, LEAD, STATUS, ITEMS, CHANGE, GRAPH, ROWS, PHOTOS, FACES, MORE, ADD, SOURCE, NOTE, BUTTONS, ENDED,
}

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

internal fun chatParts(message: RoomChatMessage): List<ChatPart> = buildList {
    if (message.mine) {
        add(if (message.edit != null) ChatPart.EDIT else ChatPart.QUESTION)
        if (message.items.isNotEmpty()) add(ChatPart.ITEMS)
        if (message.versions != null && message.edit == null) add(ChatPart.VERSIONS)
        return@buildList
    }
    val reply = message.reply
    if (message.looking.isNotEmpty()) add(ChatPart.LOOKING)
    if (message.parts.isNotEmpty() || (message.streaming && message.looking.isEmpty())) add(ChatPart.TALK)
    if (reply?.lead != null) add(ChatPart.LEAD)
    if (message.chips.isNotEmpty()) add(ChatPart.STATUS)
    if (message.items.isNotEmpty()) add(ChatPart.ITEMS)
    if (message.change != null) add(ChatPart.CHANGE)
    if (reply != null) {
        if (reply.graph != null) add(ChatPart.GRAPH)
        if (reply.rows.isNotEmpty()) add(ChatPart.ROWS)
        if (reply.photos != null) add(ChatPart.PHOTOS)
        if (reply.faces.isNotEmpty()) add(ChatPart.FACES)
        if (reply.more != null) add(ChatPart.MORE)
        if (reply.add != null) add(ChatPart.ADD)
        if (reply.source != null) add(ChatPart.SOURCE)
        if (reply.note.isNotEmpty()) add(ChatPart.NOTE)
        if (reply.buttons.isNotEmpty()) add(ChatPart.BUTTONS)
    }
    if (message.ended != null) add(ChatPart.ENDED)
}

internal fun oneChange(change: RoomChatChange): RoomChatChangeRow? = change.rows.singleOrNull()?.takeIf { change.remaining.isEmpty() }

internal fun chatPhotoRefs(message: RoomChatMessage): List<String> = buildList {
    message.reply?.rows?.mapNotNullTo(this) { it.mark?.thumb?.ref }
    message.reply?.photos?.tiles?.mapNotNullTo(this) { it.thumb?.ref }
    message.change?.rows?.mapNotNullTo(this) { it.mark?.thumb?.ref }
}

internal sealed interface ChatMenuEntry {
    val label: String

    data class Core(val action: RoomAction) : ChatMenuEntry {
        override val label: String get() = action.label
    }
    data class SelectText(override val label: String) : ChatMenuEntry
    data class ReadAloud(override val label: String, val reading: Boolean) : ChatMenuEntry
    data class Share(override val label: String) : ChatMenuEntry

    val enabled: Boolean get() = (this as? Core)?.action?.enabled ?: true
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

/** The mic is drawn when Rust names it and the phone can listen on its own. */
internal fun micShown(composer: RoomChatComposer, canDictate: Boolean): Boolean = canDictate && composer.dictate_label.isNotEmpty()

/** What the `+` offers; one entry means the key does that one directly. */
internal fun plusEntries(composer: RoomChatComposer, canVoice: Boolean): List<ChatPlus> = buildList {
    if (composer.attach_selector_id.isNotEmpty() || composer.attach_label.isNotEmpty()) add(ChatPlus.PHOTO)
    if (canVoice && composer.voice_label.isNotEmpty()) add(ChatPlus.VOICE)
}
