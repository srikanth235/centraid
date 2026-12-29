import SwiftUI

/// The tools of a page being worked on: words under each glyph, and the chosen tool on a plate.
struct RoomToolBar: View {
    let bar: Centraid_Core_V1_RoomActionBar
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 0) {
            ForEach(bar.keys, id: \.selectorID) { tool($0) }
        }
        .padding(6)
        .bandGround(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .padding(.horizontal, BandMetrics.inset)
        .padding(.top, BandMetrics.topGap)
        .bandFloor()
    }

    private func tool(_ key: Centraid_Core_V1_RoomBarKey) -> some View {
        let ink = key.destructive && !key.disabled ? StateColor.red.text : Surface.ink
        return Button { onTap(key.selectorID) } label: {
            VStack(spacing: BandMetrics.labelGap) {
                CentraidIconView(iconKey: key.icon, tint: ink, size: BandMetrics.iconSize)
                Text(key.label)
                    .centraidType("band", scales: false)
                    .fontWeight(key.on ? .semibold : .regular)
                    .foregroundStyle(ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .opacity(key.disabled ? 0.4 : 1)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background {
                if key.on { RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Surface.fill) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(BandPress(inset: 2))
        .disabled(key.disabled)
        .accessibilityLabel(key.label)
        .accessibilityAddTraits(key.on ? .isSelected : [])
        .accessibilityIdentifier(key.selectorID)
    }
}

/// The round bar over a page being worked on: the words to find, a pen's colours, or what a drag does as keys.
struct RoomFloatBarView: View {
    let bar: Centraid_Core_V1_RoomFloatBar
    let callbacks: RoomCallbacks

    @State private var seq: UInt64 = 0

    /// Two sides of one line: the field before and after, and which of them this is.
    private var spreads: Bool { bar.hasField || (bar.keys.isEmpty && !bar.label.isEmpty && !bar.hasColours) }

    var body: some View {
        HStack(spacing: 0) {
            ForEach(bar.before, id: \.selectorID) { key($0) }
            if bar.hasField { find }
            if bar.hasColours { colours }
            if spreads, !bar.hasField { Spacer(minLength: 8) }
            if !bar.label.isEmpty {
                Text(bar.label)
                    .kitType(.meta)
                    .monospacedDigit()
                    .foregroundStyle(Surface.body)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .padding(.horizontal, 8)
                    .accessibilityIdentifier("float-bar-label")
            }
            ForEach(bar.keys, id: \.selectorID) { key($0) }
        }
        .padding(.horizontal, 8)
        .frame(minHeight: bar.hasField ? 56 : 48)
        .bandGround(Capsule())
        .padding(.horizontal, BandMetrics.inset)
        .padding(.top, BandMetrics.topGap)
    }

    @ViewBuilder private var find: some View {
        if case .text(let text)? = bar.field.input {
            CentraidIconView(iconKey: "Search", tint: Surface.meta, size: BandMetrics.searchGlyph)
                .padding(.leading, 10)
                .padding(.trailing, 8)
                .accessibilityHidden(true)
            RoomTextField(
                selectorID: bar.field.selectorID,
                label: "",
                hint: bar.field.hint,
                error: "",
                focusedOnAppear: bar.field.focused,
                text: text,
                onEdit: { callbacks.change(bar.field.selectorID, $0, .text($1)) },
                bare: true,
                onTap: callbacks.tap,
                onSend: { callbacks.send(text.submitSelectorID, bar.field.selectorID, $0) }
            )
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled(true)
            .frame(maxWidth: .infinity)
        }
    }

    private var colours: some View {
        HStack(spacing: 0) {
            ForEach(bar.colours.options, id: \.id) { option in
                Button { pick(option.id) } label: {
                    Circle()
                        .fill(Color(paper: option.rgb))
                        .frame(width: 26, height: 26)
                        .overlay {
                            if option.selected {
                                Circle().strokeBorder(Surface.ink, lineWidth: 2).frame(width: 36, height: 36)
                            }
                        }
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(option.label)
                .accessibilityAddTraits(option.selected ? .isSelected : [])
                .accessibilityIdentifier("\(bar.colours.selectorID)-\(option.id)")
            }
            if !bar.keys.isEmpty {
                Rectangle()
                    .fill(Surface.border)
                    .frame(width: 1, height: 24)
                    .padding(.horizontal, 4)
                    .accessibilityHidden(true)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(bar.colours.label)
    }

    private func pick(_ id: String) {
        seq &+= 1
        callbacks.change(bar.colours.selectorID, seq, .option(id))
    }

    private func key(_ action: Centraid_Core_V1_RoomAction) -> some View {
        Button { callbacks.tap(action.selectorID) } label: {
            CentraidIconView(iconKey: action.icon, tint: action.destructive ? StateColor.red.text : Surface.ink, size: 20)
                .opacity(action.enabled ? 1 : 0.4)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(BandPress(inset: 0))
        .disabled(!action.enabled)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }
}

extension Color {
    /// 0xRRGGBB on white paper, which a dark phone does not turn.
    init(paper rgb: UInt32) {
        self.init(
            .sRGB,
            red: Double((rgb >> 16) & 0xFF) / 255,
            green: Double((rgb >> 8) & 0xFF) / 255,
            blue: Double(rgb & 0xFF) / 255
        )
    }
}
