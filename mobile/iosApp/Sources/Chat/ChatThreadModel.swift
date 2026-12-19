import Foundation

enum ChatMessagePart: String, Hashable {
    case question
    case editField
    case versions
    case work
    case answer
    case status
    case sources
    case change
    case replyChips
    case ended
    case actions
}

enum ChatMessageParts {
    static func of(_ message: Centraid_Core_V1_RoomChatMessage) -> [ChatMessagePart] {
        if message.mine {
            var parts: [ChatMessagePart] = [message.hasEdit ? .editField : .question]
            if message.hasVersions, !message.hasEdit { parts.append(.versions) }
            return parts
        }
        var parts: [ChatMessagePart] = []
        if message.hasWork { parts.append(.work) }
        if !message.text.isEmpty || !message.parts.isEmpty || (message.streaming && !message.hasWork) {
            parts.append(.answer)
        }
        if !message.chips.isEmpty { parts.append(.status) }
        if !message.items.isEmpty { parts.append(.sources) }
        if message.hasChange, ChatChangeDraw.of(message.change) != .nothing { parts.append(.change) }
        if !message.replyChips.isEmpty { parts.append(.replyChips) }
        if message.hasEnded { parts.append(.ended) }
        if !message.actions.isEmpty, !message.streaming { parts.append(.actions) }
        return parts
    }
}

enum ChatChangeDraw: Equatable {
    case card
    case receipts
    case nothing

    static func of(_ change: Centraid_Core_V1_RoomChatChange) -> ChatChangeDraw {
        switch change.state {
        case .proposed, .needsInput:
            return .card
        case .done, .undone, .notDone:
            return change.steps.contains { !$0.receipt.isEmpty } ? .receipts : .nothing
        case .dismissed, .unspecified, .UNRECOGNIZED:
            return .nothing
        }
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

enum ChatDraft {
    /// The field is drawn again beside a draft the core already holds: its next edit carries on after the
    /// core's count, or the core drops every keystroke as stale and the field keeps text it never took.
    static func appear(remote: String, acceptedSeq: UInt64, sync: inout RoomTextSync) -> String {
        sync.resume(after: acceptedSeq)
        return remote
    }

    /// A sent draft leaves the field at once, ordered after the send, so Return cannot leave it behind
    /// whatever the core's answer does. The count of the clearing edit, or none when nothing was typed.
    static func afterSend(draft: String, sync: inout RoomTextSync) -> UInt64? {
        draft.isEmpty ? nil : sync.nextSeq()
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

    static func lastQuestionKey(_ messages: [Centraid_Core_V1_RoomChatMessage]) -> String? {
        messages.last(where: \.mine)?.key
    }
}
