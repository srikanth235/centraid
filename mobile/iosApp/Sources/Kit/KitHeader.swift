import SwiftUI

/// THE PAGE'S HEADER (#1173): the title at 34 bold, and under it at most one line of scope at
/// 13 ("Trash · 3"). The keys are the system bar's, above this.
///
/// Drawn in the page and not in the bar so every app's title is one size in one place, and so
/// the page's own colour runs under it. It is a heading for VoiceOver.
struct KitHeader: View {
    let title: String
    /// A plain scope line that is just words ("All apps", "Trash · 3").
    var meta: String = ""

    var body: some View {
        // AN EMPTY TITLE DRAWS ONLY THE SCOPE LINE (#1173, round 9): an app root's title is in the
        // bar's top row (`kitRootTitle`); a room's pushed page draws it here, at the head of its content.
        VStack(alignment: .leading, spacing: 2) {
            if !title.isEmpty {
                Text(title.replacingOccurrences(of: " · ", with: "\u{00A0}· "))
                    .kitType(.title)
                    .foregroundStyle(Surface.ink)
                    // NO SCALE-DOWN (#1202): a title that shrinks stops following the text size, which the
                    // audit reads as unsupported Dynamic Type; it wraps to a second line instead.
                    .lineLimit(2)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("kit-header-title")
            }
            if !meta.isEmpty {
                Text(meta)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .kitLineLimit(1)
                    .accessibilityIdentifier("kit-header-meta")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin + 2)
        .padding(.top, 2)
        .padding(.bottom, 8)
    }
}

/// THE HEADER'S FILLED KEY (#1173): the app's create verb as a `+` in ink in every app, the one
/// filled element in the bar. The glass tool key beside it is the system's own. On iOS 26 the bar
/// draws it as glass tinted in ink; before it, a prominent circle.
struct KitAccentKey: View {
    let iconKey: String
    let label: String
    var identifier: String = "room-action"
    var enabled: Bool = true
    var outlined: Bool = false
    let action: () -> Void

    private let accent = AppAccent.shell

    @ViewBuilder var body: some View {
        if outlined {
            Button(action: action) {
                CentraidIconView(iconKey: iconKey, tint: Surface.ink, size: 18)
                    .frame(width: 30, height: 30)
            }
            .buttonStyle(.bordered)
            .headerKeyTarget()
            .buttonBorderShape(.circle)
            .tint(Surface.ink)
            .disabled(!enabled)
            .accessibilityLabel(label)
            .accessibilityIdentifier(identifier)
        } else {
            solid
        }
    }

    private var solid: some View {
        Button(action: action) {
            CentraidIconView(iconKey: iconKey, tint: accent.onFill, size: 18)
                .frame(width: 30, height: 30)
        }
        .buttonStyle(.borderedProminent)
        .headerKeyTarget()
        .buttonBorderShape(.circle)
        .tint(accent.fill)
        .disabled(!enabled)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }
}
