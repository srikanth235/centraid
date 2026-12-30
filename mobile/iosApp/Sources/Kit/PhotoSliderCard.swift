import SwiftUI

/// One named value and its track. The number is the core's; the thumb is the finger's while it is down.
struct PhotoSliderCard: View {
    let slider: Centraid_Core_V1_RoomPhotoSlider
    let selectorID: String
    let callbacks: RoomCallbacks

    @Environment(\.appAccent) private var accent
    @State private var value: Double = 0
    @State private var moving = false
    @State private var sent: Int32?

    private var ends: ClosedRange<Double> { Double(slider.least)...Double(max(slider.most, slider.least + 1)) }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(slider.label)
                    .foregroundStyle(Surface.ink)
                Spacer(minLength: 8)
                Text(slider.valueLabel)
                    .monospacedDigit()
                    .foregroundStyle(Surface.meta)
            }
            .kitType(.row)
            track.tint(accent.fill).id(selectorID + slider.label)
        }
        .padding(.horizontal, 16)
        .padding(.top, 12)
        .padding(.bottom, 10)
        .kitCard()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(slider.label)
        .accessibilityValue(slider.valueLabel)
        .accessibilityAdjustableAction { step($0) }
        .accessibilityIdentifier(selectorID)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
        .onChange(of: slider.value, initial: true) { _, now in if !moving { value = Double(now) } }
        .onChange(of: selectorID + slider.label) { value = Double(slider.value) }
        .onChange(of: value) { _, now in
            if moving { send(Int32(now.rounded()), moving: true) }
        }
    }

    @ViewBuilder private var track: some View {
        if #available(iOS 26, *) {
            Slider(
                value: $value, in: ends, neutralValue: Double(slider.neutral), label: { Text(slider.label) },
                onEditingChanged: edited
            )
        } else {
            Slider(value: $value, in: ends, onEditingChanged: edited)
        }
    }

    private func edited(_ down: Bool) {
        if down {
            sent = nil
            moving = true
            return
        }
        send(Int32(value.rounded()), moving: false)
        moving = false
    }

    private func step(_ way: AccessibilityAdjustmentDirection) {
        let hop = max(1, (slider.most - slider.least) / 20)
        let next = slider.value + (way == .increment ? hop : -hop)
        send(min(max(next, slider.least), slider.most), moving: false)
    }

    private func send(_ next: Int32, moving: Bool) {
        guard !moving || next != sent else { return }
        sent = next
        callbacks.canvas(.with {
            $0.selectorID = selectorID
            $0.photoSlid.value = next
            $0.photoSlid.moving = moving
        })
    }
}

/// The photo small, once in the colours of each choice.
struct PhotoLooksRow: View {
    let choice: Centraid_Core_V1_RoomChoice
    let callbacks: RoomCallbacks
    let pick: (String) -> Void

    @State private var pixels: PhotoPreviewPixels?
    @State private var looks: [CGImage?] = []
    @Environment(\.displayScale) private var displayScale

    private static let side: CGFloat = 64

    private var thumb: Centraid_Core_V1_RoomThumb { choice.mark.thumb }
    private var colours: [PhotoColours] { choice.options.map { PhotoColours($0.colours) } }

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(alignment: .top, spacing: 12) {
                ForEach(Array(choice.options.enumerated()), id: \.element.id) { index, option in
                    Button { pick(option.id) } label: { tile(index, option) }
                        .buttonStyle(.plain)
                        .accessibilityLabel(option.label)
                        .accessibilityAddTraits(option.selected ? .isSelected : [])
                        .accessibilityIdentifier("\(choice.selectorID)-\(option.id)")
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.vertical, 6)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(choice.label)
        .task(id: thumb.ref) {
            let place = await callbacks.photoPaths?([thumb.ref])[thumb.ref]
            guard let place, !Task.isCancelled else { return }
            pixels = await PhotoPreviewPixels.load(place, edge: Int(Self.side * displayScale * 1.5))
        }
        .task(id: LooksKey(loaded: pixels != nil, colours: colours)) {
            guard let pixels else { return }
            let wanted = colours
            let made = await Task.detached { wanted.map { pixels.coloured($0) } }.value
            if !Task.isCancelled { looks = made }
        }
    }

    private func tile(_ index: Int, _ option: Centraid_Core_V1_RoomOption) -> some View {
        VStack(spacing: 6) {
            Color.clear
                .overlay {
                    if looks.indices.contains(index), let look = looks[index] {
                        Image(decorative: look, scale: 1).resizable().scaledToFill()
                    } else {
                        KitHue.color(thumb.hueKey, scheme: .light) ?? Surface.fill
                    }
                }
                .frame(width: Self.side, height: Self.side)
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay {
                    if option.selected {
                        RoundedRectangle(cornerRadius: 16, style: .continuous)
                            .strokeBorder(Surface.ink, lineWidth: 2)
                            .padding(-4)
                    }
                }
            Text(option.label)
                .kitType(.meta)
                .fontWeight(option.selected ? .semibold : .regular)
                .foregroundStyle(option.selected ? Surface.ink : Surface.body)
                .lineLimit(1)
        }
        .frame(minWidth: Self.side)
        .contentShape(Rectangle())
    }

    private struct LooksKey: Equatable {
        let loaded: Bool
        let colours: [PhotoColours]
    }
}
