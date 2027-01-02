import Foundation

enum ChatMessagePart: String, Hashable {
    case question
    case editField
    case versions
    case looking
    case talk
    case lead
    case graph
    case rows
    case photos
    case faces
    case more
    case add
    case source
    case change
    case items
    case status
    case note
    case buttons
    case ended
}

enum ChatMessageParts {
    /// `contracts/screens/chat-parts.json`: both phones draw these parts in this order.
    static func of(_ message: Centraid_Core_V1_RoomChatMessage) -> [ChatMessagePart] {
        if message.mine {
            var parts: [ChatMessagePart] = [message.hasEdit ? .editField : .question]
            if !message.items.isEmpty { parts.append(.items) }
            if message.hasVersions, !message.hasEdit { parts.append(.versions) }
            return parts
        }
        var parts: [ChatMessagePart] = []
        if !message.looking.isEmpty { parts.append(.looking) }
        if !message.parts.isEmpty { parts.append(.talk) }
        if message.reply.hasLead { parts.append(.lead) }
        if !message.chips.isEmpty { parts.append(.status) }
        if !message.items.isEmpty { parts.append(.items) }
        if message.hasChange { parts.append(.change) }
        parts += things(message.reply)
        if !message.reply.note.isEmpty { parts.append(.note) }
        if !message.reply.buttons.isEmpty { parts.append(.buttons) }
        if message.hasEnded { parts.append(.ended) }
        return parts
    }

    private static func things(_ reply: Centraid_Core_V1_RoomChatReply) -> [ChatMessagePart] {
        var parts: [ChatMessagePart] = []
        if reply.hasGraph { parts.append(.graph) }
        if !reply.rows.isEmpty { parts.append(.rows) }
        if reply.hasPhotos { parts.append(.photos) }
        if !reply.faces.isEmpty { parts.append(.faces) }
        if reply.hasMore { parts.append(.more) }
        if reply.hasAdd { parts.append(.add) }
        if reply.hasSource { parts.append(.source) }
        return parts
    }
}

/// The first photo is large, up to two stand beside it and the rest share the row under it.
struct ChatPhotoLayout {
    let beside: Int
    let under: Int

    init(count: Int) {
        beside = min(max(count - 1, 0), 2)
        under = max(count - 3, 0)
    }
}

enum ChatMenuEntry: Equatable {
    case core(String)
    case selectText
    case readAloud
    case share
}

enum ChatMenu {
    /// Copy, Select text, Read aloud, then Edit or Try again, then Share. Rust's `menu` is Copy first, then
    /// Edit or Try again; the shell inserts what only it can do, when Rust gave the words for it.
    static func entries(_ message: Centraid_Core_V1_RoomChatMessage) -> [ChatMenuEntry] {
        let core = message.menu.map { ChatMenuEntry.core($0.selectorID) }
        var entries: [ChatMenuEntry] = []
        if let copy = core.first { entries.append(copy) }
        if !message.selectTextLabel.isEmpty, !message.text.isEmpty { entries.append(.selectText) }
        if !message.readAloudLabel.isEmpty, !message.text.isEmpty { entries.append(.readAloud) }
        entries += core.dropFirst()
        if !message.shareLabel.isEmpty, !message.text.isEmpty { entries.append(.share) }
        return entries
    }
}

enum ChatSendKey: Equatable {
    case faint
    case ready
    case stop

    static func of(streaming: Bool, draftIsEmpty: Bool, hasAttachment: Bool, enabled: Bool) -> ChatSendKey {
        if streaming { return .stop }
        return enabled && (!draftIsEmpty || hasAttachment) ? .ready : .faint
    }
}

/// How a setup card draws its keys: a choice of two sits side by side, one outlined key stands alone.
enum ChatSetupKeys: Equatable {
    case stacked
    case choice
    case outlinedOnly

    static func of(phase: Centraid_Core_V1_RoomChatPhase, actions: Int) -> ChatSetupKeys {
        if phase == .askMobileData, actions == 2 { return .choice }
        if phase == .lowStorage { return .outlinedOnly }
        return .stacked
    }
}

enum ChatBand {
    /// The shell band stands under the composer and gives way to the keyboard.
    static func shown(hasBand: Bool, isChat: Bool, keyboardUp: Bool) -> Bool {
        hasBand && !(isChat && keyboardUp)
    }
}

enum ChatPlusItem: Equatable {
    case photo
    case voice

    static func items(attachSelectorID: String, voiceAvailable: Bool) -> [ChatPlusItem] {
        var items: [ChatPlusItem] = []
        if !attachSelectorID.isEmpty { items.append(.photo) }
        if voiceAvailable { items.append(.voice) }
        return items
    }
}

enum ChatThreadScroll {
    /// A new question lands at the top of the viewport and holds there; an answer growing follows the
    /// bottom only for a reader who went there.
    static func followsBottom(atBottom: Bool, held: Bool, streaming: Bool) -> Bool { atBottom && !held && streaming }

    /// The key to the latest covers the page, so it stands only over more than a third of a page unread.
    static func offersLatest(hidden: CGFloat, viewport: CGFloat) -> Bool { viewport > 0 && hidden > viewport / 3 }

    static func lastQuestionKey(_ messages: [Centraid_Core_V1_RoomChatMessage]) -> String? {
        messages.last(where: \.mine)?.key
    }
}
