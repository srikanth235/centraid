import Foundation

/// A TEXT FIELD'S TYPING AGAINST THE MACHINE'S ECHOES.
///
/// The member's text lives in the view (the only place a keystroke exists
/// before the machine hears it) and each change goes over as the screen's edit
/// event. The machine's value comes back later: an echo of an earlier
/// keystroke, a save that landed with an older draft, or a value the member
/// never typed (a load, a splice, a clear after submit). Only the last kind may
/// replace what is typed; an echo taken back drops every keystroke since
/// ("Body of the alk note", the #1047 walk). One per field, remembered with it.
///
/// A class: a field holds one in `@State` and it remembers across the view's
/// updates (#1135). `TypedTextTests` holds the cases it was written against.
final class TypedText {
    /// Sent and not yet heard back, oldest first.
    private var inFlight: [String] = []
    /// The value the machine last said that the field had typed or adopted.
    private var heard: String
    /// What the machine was last told, or last adopted from it.
    private var last: String

    init(initial: String) {
        heard = initial
        last = initial
    }

    /// The member typed `next`: `true` when it is to be sent as the edit.
    func edited(next: String) -> Bool {
        if next == last { return false }
        last = next
        inFlight.append(next)
        return true
    }

    /// The machine now says `value` while the field shows `shown`: the text the
    /// field adopts, or `nil` to keep what it shows. `open` is the screen's own
    /// "this came from the vault" gate (an autosave editor's reload while
    /// CLEAN); a field with no such signal leaves it open.
    func answer(value: String, shown: String, open: Bool = true) -> String? {
        // AN ECHO. The machine answers in order, so the newest keystroke heard
        // means every one before it was heard too (the states between may
        // have been conflated away).
        if value == last {
            inFlight.removeAll()
            heard = value
            return nil
        }
        if let at = inFlight.firstIndex(of: value) {
            inFlight.removeFirst(at + 1)
            heard = value
            return nil
        }
        if value == shown || !open { return nil }
        // A SAVE THAT LANDED BEFORE THE NEWEST KEYSTROKES WERE HEARD: its
        // value is the last one heard, and the keystrokes since are on their way.
        if !inFlight.isEmpty && value == heard { return nil }
        inFlight.removeAll()
        heard = value
        last = value
        return value
    }

    /// A code whose boxes draw the machine's `value` over a field nobody sees: the text that field adopts,
    /// or `nil`. The same code in other letters stays as typed and a shorter one is a late echo, so fast
    /// typing never loses a character. What runs past a full code goes, or Delete would seem to do nothing.
    func answerCode(value: String, shown: String, slots: Int) -> String? {
        let said = Self.squashed(value)
        let typed = Self.squashed(shown)
        if let at = inFlight.firstIndex(where: { Self.squashed($0) == said }) {
            inFlight.removeFirst(at + 1)
            heard = value
            return nil
        }
        let cleared = said.isEmpty && !heard.isEmpty
        guard typed.hasPrefix(said), !cleared else { return answer(value: value, shown: shown) }
        heard = value
        if said == typed {
            inFlight.removeAll()
            return nil
        }
        guard said.count == slots else { return nil }
        inFlight.removeAll()
        last = value
        return value
    }

    private static func squashed(_ text: String) -> String {
        String(text.lowercased().compactMap { c -> Character? in
            switch c {
            case "-", " ": nil
            case "o": "0"
            case "i", "l": "1"
            default: c
            }
        })
    }
}
