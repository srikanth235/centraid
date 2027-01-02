import SwiftUI

struct RoomMadeBlock: View {
    let made: Centraid_Core_V1_RoomMade
    let onTap: (String) -> Void

    @ScaledMetric(relativeTo: .title2) private var wordsSize: CGFloat = 24
    @ScaledMetric(relativeTo: .title) private var pinSize: CGFloat = 34

    var body: some View {
        VStack(spacing: 6) {
            Text(verbatim: made.text)
                .font(.system(size: made.large ? pinSize : wordsSize, weight: .medium, design: .monospaced))
                .foregroundStyle(Surface.ink)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, minHeight: 74)
                .privacySensitive()
                .accessibilityIdentifier("made/value")
            again
        }
        .padding(.horizontal, 16)
        .padding(.top, 22)
        .padding(.bottom, 14)
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 14)
        .padding(.bottom, 4)
    }

    private var again: some View {
        Button { onTap(made.again.selectorID) } label: {
            HStack(spacing: 8) {
                CentraidIconView(iconKey: made.again.icon, tint: Surface.ink, size: 18)
                Text(made.again.label)
                    .kitType(.action)
                    .foregroundStyle(Surface.ink)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(made.again.selectorID)
    }
}

struct RoomSliderField: View {
    let field: Centraid_Core_V1_RoomField
    let slider: Centraid_Core_V1_RoomSlider
    let onChange: (UInt64, Int64) -> Void

    @State private var at: Double
    @State private var seq: UInt64 = 0
    @Environment(\.appAccent) private var accent

    init(
        field: Centraid_Core_V1_RoomField,
        slider: Centraid_Core_V1_RoomSlider,
        onChange: @escaping (UInt64, Int64) -> Void
    ) {
        self.field = field
        self.slider = slider
        self.onChange = onChange
        _at = State(initialValue: Double(slider.value))
    }

    private var chosen: Int64 { Int64(at.rounded()) }

    private var ends: ClosedRange<Double> {
        Double(slider.least)...Double(max(slider.most, slider.least + 1))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(field.label).foregroundStyle(Surface.ink)
                Spacer(minLength: 0)
                Text("\(chosen)").foregroundStyle(Surface.meta).monospacedDigit()
            }
            .kitType(.row)
            .accessibilityHidden(true)
            Slider(value: $at, in: ends, step: 1)
                .tint(accent.fill)
                .accessibilityLabel(field.label)
                .accessibilityValue("\(chosen)")
                .accessibilityIdentifier(field.selectorID)
        }
        .padding(.vertical, 6)
        .onChange(of: chosen) { _, next in
            guard next != slider.value else { return }
            seq &+= 1
            onChange(seq, next)
        }
        .onChange(of: slider.value) { _, next in
            if next != chosen { at = Double(next) }
        }
    }
}
