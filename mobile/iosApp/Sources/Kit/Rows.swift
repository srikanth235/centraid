import SwiftUI

private enum FirstLineCenter: AlignmentID {
    static func defaultValue(in dimensions: ViewDimensions) -> CGFloat { dimensions[VerticalAlignment.center] }
}

extension VerticalAlignment {
    static let firstLineCenter = VerticalAlignment(FirstLineCenter.self)
}

extension View {
    func alignFirstLineCenter() -> some View {
        alignmentGuide(.firstLineCenter) { size in
            (size.height - (size[.lastTextBaseline] - size[.firstTextBaseline])) / 2
        }
    }
}

/// The press every tappable kit row shows: `bgPress` under the row while held.
struct KitRowPress: ButtonStyle {
    @Environment(\.colorScheme) private var scheme

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(configuration.isPressed ? Surface.fill : Color.clear)
    }
}

struct OptionalIdentifier: ViewModifier {
    let identifier: String
    func body(content: Content) -> some View {
        if identifier.isEmpty { content } else { content.accessibilityIdentifier(identifier) }
    }
}

/// THE NEXT PAGE, ASKED FOR. A paged list's foot: shown only while the data
/// names a next cursor, and quiet while a page-one re-read is in flight (the
/// kit's `PagedList` refuses a next page then anyway).
struct ShowMoreFooter: View {
    let visible: Bool
    var loading: Bool = false
    var label: String = KitWords.SHOW_MORE
    let onMore: () -> Void

    var body: some View {
        if visible {
            HStack {
                Spacer()
                KitOutlineButton(label: label, action: onMore)
                    .disabled(loading)
                    .accessibilityIdentifier("kit-show-more")
                Spacer()
            }
            .padding(.vertical, 12)
        }
    }
}

/// Where the words of a grouped row start, past the card's own inset and each mark before them.
enum KitRowDivider {
    static let gap: CGFloat = 12

    static func start(inset: CGFloat, marks: [CGFloat]) -> CGFloat {
        marks.reduce(inset) { $0 + $1 + gap }
    }
}

/// The row divider every kit row draws: a hairline inset by the page margin,
/// or by `inset` where the row's words start further in (Tasks' circle).
struct KitHairline: View {
    var inset: CGFloat = CentraidGeometry.pageMargin

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Rectangle()
            .fill(Surface.line)
            .frame(height: CentraidGeometry.hairline)
            .padding(.leading, inset)
    }
}

/// A ROW'S HUE, AS THE THEME SPELLS IT. Machines send the colour role
/// (`cRose`); a few still send the wheel key (`rose`). Both resolve here, and
/// anything the emitted table lacks draws no rule — `Theme.color` traps on an
/// unknown role, and a row must never crash on what the vault stored.
enum KitHue {
    static func role(_ key: String) -> String? {
        guard !key.isEmpty else { return nil }
        if centraidColorRoles.contains(key) { return key }
        let wheel = "c" + String(key.prefix(1)).uppercased() + String(key.dropFirst())
        return centraidColorRoles.contains(wheel) ? wheel : nil
    }
}

extension KitHue {
    private static let apps: Set<String> = ["calendar", "reminders", "photos", "money", "health", "people", "locker", "notes", "docs"]

    /// A BARE APP ID, or `app.<id>` (older rooms still send that form).
    static func appId(_ key: String) -> String? {
        let bare = key.hasPrefix("app.") ? String(key.dropFirst(4)) : key
        return apps.contains(bare) ? bare : nil
    }

    /// The colour a glyph, thumb or mark wears: an app's own accent, else a wheel role.
    static func color(_ key: String, scheme: ColorScheme) -> Color? {
        if let state = StateColor.allCases.first(where: { key == "state.\($0)" }) { return state.fill }
        if let app = appId(key) { return AppAccent(app).fill }
        if let list = listColor(key) { return list }
        return role(key).map { Theme.color($0, scheme) }
    }

    /// A list's own colour key (Reminders lists, Calendar calendars, Money categories).
    static func listColor(_ key: String) -> Color? {
        switch key.lowercased() {
        case "blue": Color(CentraidAsset.listBlue)
        case "graphite": Color(CentraidAsset.listGraphite)
        case "indigo": Color(CentraidAsset.listIndigo)
        case "mustard": Color(CentraidAsset.listMustard)
        case "orchid": Color(CentraidAsset.listOrchid)
        case "petrol": Color(CentraidAsset.listPetrol)
        case "raspberry": Color(CentraidAsset.listRaspberry)
        case "violet": Color(CentraidAsset.listViolet)
        default: nil
        }
    }
}
