import SwiftUI
import UIKit

/// The core keeps the note's one history. This leads the phone's own ways to it: shake, the three-finger
/// gestures, Command-Z and Shift-Command-Z.
final class NoteHistory: UndoManager {
    typealias Key = Centraid_Core_V1_RoomNoteKey

    private var keys: (undo: Key, redo: Key)?
    private var press: (Key) -> Void = { _ in }

    func show(undo: Key, redo: Key, press: @escaping (Key) -> Void) {
        keys = (undo, redo)
        self.press = press
    }

    override var canUndo: Bool { keys?.undo.action.enabled ?? false }
    override var canRedo: Bool { keys?.redo.action.enabled ?? false }

    override func undo() {
        if canUndo, let keys { press(keys.undo) }
    }

    override func redo() {
        if canRedo, let keys { press(keys.redo) }
    }
}

struct NoteHistoryKeys: View {
    struct Shown: Equatable {
        let undo: NoteHistory.Key
        let redo: NoteHistory.Key
        let history: NoteHistory
    }

    let shown: Shown

    var body: some View {
        HStack(spacing: 0) {
            key(shown.undo, shown.history.undo)
            key(shown.redo, shown.history.redo)
        }
        .headerKeyPlate()
        .accessibilityElement(children: .contain)
    }

    private func key(_ key: NoteHistory.Key, _ press: @escaping () -> Void) -> some View {
        Button(action: press) {
            CentraidIconView(iconKey: key.action.icon, tint: Surface.ink, size: 20)
                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!key.action.enabled)
        .opacity(key.action.enabled ? 1 : 0.35)
        .accessibilityLabel(key.action.label)
        .accessibilityIdentifier(key.action.selectorID)
    }
}

/// The history of the note being written in, for the page's top bar.
struct NoteHistoryShown: PreferenceKey {
    static let defaultValue: NoteHistoryKeys.Shown? = nil
    static func reduce(value: inout NoteHistoryKeys.Shown?, nextValue: () -> NoteHistoryKeys.Shown?) { value = value ?? nextValue() }
}
