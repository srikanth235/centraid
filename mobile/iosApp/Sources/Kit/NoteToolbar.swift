import SwiftUI
import UIKit

struct NoteToolbar: View, Equatable {
    typealias Format = Centraid_Core_V1_RoomNoteFormat

    let keys: [Centraid_Core_V1_RoomNoteKey]
    let inForce: Set<Format>
    let idle: Set<Format>
    let hides: Bool
    let press: (Format) -> Void

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.keys == b.keys && a.inForce == b.inForce && a.idle == b.idle && a.hides == b.hides
    }

    var body: some View {
        KitKeyboardToolbar(items: keys, hideIdentifier: "note-format-hide", hides: hides) { key in
            if key.menu.isEmpty {
                KitKeyboardKey(
                    iconKey: key.action.icon, label: key.action.label, identifier: key.action.selectorID,
                    selected: inForce.contains(key.format), enabled: acts(key)
                ) { press(key.format) }
            } else {
                Menu { NoteKeyMenu(entries: key.menu, inForce: inForce, idle: idle, press: press) } label: { face(key.action) }
                    .menuOrder(.fixed)
                    .disabled(!acts(key))
                    .accessibilityLabel(key.action.label)
                    .accessibilityIdentifier(key.action.selectorID)
            }
        }
    }

    private func acts(_ key: Centraid_Core_V1_RoomNoteKey) -> Bool { key.action.enabled && !idle.contains(key.format) }

    @ViewBuilder
    private func face(_ action: Centraid_Core_V1_RoomAction) -> some View {
        if action.icon == "TextStyle" {
            NoteStyleKeyGlyph()
        } else if action.icon.isEmpty {
            HStack(spacing: 4) {
                Text(action.label).kitType(.key, scales: false).lineLimit(1).foregroundStyle(Surface.ink)
                CentraidIconView(iconKey: "ChevronDown", tint: Surface.ink, size: 16)
            }
            .fixedSize()
            .padding(.horizontal, 10)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        } else {
            KitKeyboardGlyph(iconKey: action.icon)
        }
    }
}

private struct NoteKeyMenu: View {
    let entries: [Centraid_Core_V1_RoomNoteKey]
    let inForce: Set<NoteToolbar.Format>
    let idle: Set<NoteToolbar.Format>
    let press: (NoteToolbar.Format) -> Void

    private var groups: [[Centraid_Core_V1_RoomNoteKey]] {
        entries.filter { !$0.inRow }.reduce(into: [[]]) { groups, entry in
            if entry.divided, groups.last?.isEmpty == false { groups.append([]) }
            groups[groups.count - 1].append(entry)
        }
    }

    var body: some View {
        let row = entries.filter(\.inRow)
        if !row.isEmpty {
            ControlGroup {
                ForEach(row, id: \.format) { entry($0) }
            }
            .controlGroupStyle(.compactMenu)
        }
        ForEach(Array(groups.enumerated()), id: \.offset) { _, group in
            Section {
                ForEach(group, id: \.format) { entry($0) }
            }
        }
    }

    @ViewBuilder
    private func entry(_ key: Centraid_Core_V1_RoomNoteKey) -> some View {
        Group {
            if inForce.contains(key.format) {
                Toggle(isOn: Binding(get: { true }, set: { _ in press(key.format) })) { label(key) }
            } else {
                Button(role: key.action.destructive ? .destructive : nil) { press(key.format) } label: { label(key) }
            }
        }
        .disabled(!key.action.enabled || idle.contains(key.format))
        .accessibilityIdentifier(key.action.selectorID)
    }

    @ViewBuilder
    private func label(_ key: Centraid_Core_V1_RoomNoteKey) -> some View {
        if let image = RoomMenuContent.menuIcon(key.action.icon) {
            let ink = UIColor(key.action.destructive ? StateColor.red.text : Surface.ink)
            Label { Text(key.action.label) } icon: { Image(uiImage: image.withTintColor(ink, renderingMode: .alwaysOriginal)) }
        } else {
            Text(key.action.label)
        }
    }
}

struct NoteStyleKeyGlyph: View {
    var body: some View {
        Text("Aa")
            .kitType(.key, scales: false)
            .lineLimit(1)
            .fixedSize()
            .foregroundStyle(Surface.ink)
            .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
            .accessibilityHidden(true)
    }
}
