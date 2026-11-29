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
        // AN EMPTY TITLE DRAWS ONLY THE SCOPE LINE (#1173, round 9): the title is in the bar's top
        // row (`kitRootTitle` / the inline title of a pushed page), never on a line of its own.
        VStack(alignment: .leading, spacing: 2) {
            if !title.isEmpty {
                Text(title)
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

/// THE HEADER'S FILLED KEY (#1173): the app's create verb as a `+` in the app's accent, white
/// glyph on its fill, the one filled element in the bar. The glass tool key beside it is the
/// system's own. On iOS 26 the bar draws it as tinted glass; before it, a prominent circle.
struct KitAccentKey: View {
    let iconKey: String
    let label: String
    var identifier: String = "room-action"
    var enabled: Bool = true
    /// THE APP'S COLOUR, stated: a toolbar item is hosted by the navigation bar and does not
    /// inherit the place's environment, so the place hands its accent in.
    var accent: AppAccent = .shell
    let action: () -> Void

    var body: some View {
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
