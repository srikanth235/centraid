import SwiftUI

struct RoomSetsBlock: View {
    let sets: Centraid_Core_V1_RoomSets
    let callbacks: RoomCallbacks

    @Environment(\.dynamicTypeSize) private var size

    private var largest: Bool { size >= Theme.reflowSize }

    var body: some View {
        VStack(alignment: .leading, spacing: largest ? 12 : 0) {
            if !largest { heading }
            ForEach(sets.rows, id: \.tickSelectorID) { row in
                RoomSetLine(row: row, columns: sets.columns, largest: largest, callbacks: callbacks)
            }
        }
        .padding(.horizontal, largest ? 14 : 10)
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("block-sets")
    }

    private var heading: some View {
        HStack(spacing: 8) {
            ForEach(Array(sets.columns.enumerated()), id: \.offset) { index, words in
                Text(words)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .modifier(RoomSetColumn(index: index, count: sets.columns.count))
            }
        }
        .accessibilityHidden(true)
    }
}

/// The first column holds the set's number and the last its tick; the others share what is left.
private struct RoomSetColumn: ViewModifier {
    let index: Int
    let count: Int

    func body(content: Content) -> some View {
        if index == 0 {
            content.frame(width: 28)
        } else if index == count - 1 {
            content.frame(width: CentraidGeometry.targetMinCoarse)
        } else {
            content.frame(maxWidth: .infinity)
        }
    }
}

private struct RoomSetLine: View {
    let row: Centraid_Core_V1_RoomSetRow
    let columns: [String]
    let largest: Bool
    let callbacks: RoomCallbacks

    @Environment(\.appAccent) private var accent

    private var errors: [String] { row.boxes.map(\.error).filter { !$0.isEmpty } }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if largest {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(column(0)) \(row.label)").kitType(.key).foregroundStyle(Surface.ink)
                            .accessibilityHidden(true)
                        if !row.last.isEmpty { last("\(column(1)): \(row.last)") }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    tick
                }
                HStack(alignment: .bottom, spacing: 8) {
                    ForEach(Array(row.boxes.enumerated()), id: \.element.selectorID) { index, box in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(column(index + 2)).kitType(.meta).foregroundStyle(Surface.meta)
                                .accessibilityHidden(true)
                            RoomNumberBox(field: box, callbacks: callbacks)
                        }
                    }
                }
            } else {
                HStack(spacing: 8) {
                    Text(row.label)
                        .kitType(.row)
                        .foregroundStyle(Surface.meta)
                        .frame(width: 28)
                        .accessibilityHidden(true)
                    last(row.last)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .frame(maxWidth: .infinity)
                    ForEach(row.boxes, id: \.selectorID) { box in
                        RoomNumberBox(field: box, callbacks: callbacks).frame(maxWidth: .infinity)
                    }
                    tick
                }
                .frame(minHeight: 48)
            }
            ForEach(errors, id: \.self) { message in
                Text(message).kitType(.meta).foregroundStyle(StateColor.red.text)
            }
        }
    }

    private func column(_ index: Int) -> String {
        columns.indices.contains(index) ? columns[index] : ""
    }

    private func last(_ words: String) -> some View {
        Text(words)
            .kitType(.row)
            .monospacedDigit()
            .foregroundStyle(Surface.meta)
            .accessibilityLabel(row.lastA11Y)
            .accessibilityHidden(row.last.isEmpty)
    }

    private var tick: some View {
        KitCheckBox(
            state: row.ticked ? .on : .off,
            label: row.tickA11Y,
            identifier: row.tickSelectorID,
            round: true,
            tint: row.ticked ? accent.fill : nil
        ) { callbacks.tap(row.tickSelectorID) }
    }
}

private struct RoomNumberBox: View {
    let field: Centraid_Core_V1_RoomField
    let callbacks: RoomCallbacks

    var body: some View {
        RoomTextField(
            selectorID: field.selectorID,
            label: field.label,
            hint: field.hint,
            error: "",
            focusedOnAppear: field.focused,
            text: field.text,
            onEdit: { seq, text in callbacks.change(field.selectorID, seq, .text(text)) },
            bare: true,
            centred: true,
            onTap: callbacks.tap,
            onSend: { _ in }
        )
        .environment(\.roomLabelHidden, true)
        .padding(.horizontal, 4)
        .frame(maxWidth: .infinity, minHeight: 40)
        .background(Surface.fill, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay {
            if !field.error.isEmpty {
                RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(StateColor.red.text, lineWidth: 1.5)
            }
        }
        .accessibilityHint(field.error)
    }
}
