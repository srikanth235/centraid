import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// THE BAND — invariant 1 (#1020, wave A; v0 `screens/home/HomeBand.tsx`).
///
/// One band, never app-themed, never scrolled away, frame destinations only.
/// Rust (`Navigation.band`) decides which destinations and in what order; this
/// file draws them and names the one that was pressed. Where a press GOES is
/// the navigator's, which is why nothing here routes.
///
/// **NO ACTIVE BAR, NO TINTED CHIP, NO BADGE.** Selection is carried by the
/// label's weight and ink alone: `band` (400) in `textSoft` when it is not the
/// current place, `control` (600) in full ink when it is. A pill, a dot or a
/// count would each be a second thing to read in a strip that exists to be read
/// at a glance.
///
/// It is a `TabView`'s opposite on purpose. Apps are COVERS pushed over Home,
/// so the band is native-stack chrome drawn at the foot of Home — a tab bar
/// would make every app a peer of Home and leave nowhere for a cover to come
/// from.
///
/// One place in the band, as Rust worded it (`ShellBandTab`) or, for the two
/// places this shell still hosts itself, as `HomeView` words them for now.
struct BandPlace: Hashable {
    let id: String
    let label: String
    let spoken: String
    let iconKey: String
    let selected: Bool
}

struct HomeBand: View {
    let places: [BandPlace]
    let onSelect: (String) -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 0) {
            ForEach(places, id: \.id) { place in
                BandTab(
                    iconKey: place.iconKey,
                    label: place.label,
                    // SPEAK WHAT IS PAINTED, and which place is the current one.
                    spoken: place.spoken,
                    selected: place.selected,
                    identifier: place.id,
                    onPress: { onSelect(place.id) }
                )
            }
        }
        .padding(BandMetrics.platePad)
        // THE BAND FLOATS (§G), never a flush bar, on the same ground as every
        // app's band: Liquid Glass on iOS 26, the fallback before it, and solid
        // `bgElev` with its `lineStrong` edge under Reduce Transparency or
        // Increase Contrast. A pill, so the ends are exact semicircles.
        .bandGround(Capsule())
        .padding(.horizontal, BandMetrics.inset)
        .padding(.top, BandMetrics.topGap)
        .bandFloor()
        // THE SHELL'S BAND CAPS AT THE READABLE COLUMN and centres (ruling 27, #1202): on an iPad it
        // stood the screen's whole width under Home, Chat and Backup while the apps' bands were capped.
        .readableColumn()
        // `.contain`, or the plate's identifier REPLACES each tab's own: the
        // hierarchy showed every tab as `home-band`, so no flow could select
        // Chat or More by id.
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("home-band")
    }
}

private struct BandTab: View {
    let iconKey: String
    let label: String
    let spoken: String
    let selected: Bool
    let identifier: String
    let onPress: () -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Button(action: onPress) {
            VStack(spacing: BandMetrics.labelGap) {
                ZStack {
                    CentraidIconView(
                        iconKey: iconKey,
                        // Inactive is `textFaint` — never the label's token,
                        // never an app's hue. The band carries no identity.
                        tint: selected ? Surface.ink : Surface.meta,
                        size: BandMetrics.iconSize,
                        strokeWidth: CentraidGeometry.appMarkStroke
                    )
                }
                .frame(width: BandMetrics.markSize, height: BandMetrics.markSize)
                Text(label)
                    // The same 11/15 rung either way, so a tap cannot reflow
                    // the strip, and it HOLDS at every text size: `control`
                    // scales elsewhere, so the active half says `scales: false`.
                    .centraidType(selected ? "control" : "band", scales: false)
                    .foregroundStyle(selected ? Surface.ink : Surface.meta)
                    .lineLimit(1)
                    .multilineTextAlignment(.center)
            }
            // The gutter is on the TAB and not the label, so the 44pt target is
            // unchanged by it.
            .padding(.top, BandMetrics.tabTop)
            .padding(.bottom, BandMetrics.tabBottom)
            .padding(.horizontal, 4)
            .frame(maxWidth: .infinity, minHeight: BandMetrics.tabMinHeight)
            // A plain button answers only where it draws: without this, beside the word is dead.
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(spoken)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
    }
}

/// A ROUND KEY ON THE BAND: Home at the leading end and the app's search at the trailing end are
/// this one view — as wide as the plate is tall, so the pill rung makes a circle and not an oval,
/// on the same glass (`bandGround`, `bg` when solid). On iOS 26 the glass itself answers the
/// finger; wherever it is not glass, `bgPress` is the held ground, like every other press on the band.
struct BandKey: View {
    let iconKey: String
    let spoken: String
    let identifier: String
    /// A key standing ALONE (a page that ends with no plate and no search; a locked Locker keeps its
    /// dimmed plate and is not one): glass has nothing to
    /// sit beside and over a flat page reads as a heavy ring, so it is the board's soft card
    /// disc with a faint hairline and a soft shadow.
    var flat: Bool = false
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.platesOverPhotos) private var overPhotos

    var body: some View {
        let liquid = !flat && !overPhotos && BandMetrics.usesLiquidGlass(reduceTransparency: reduceTransparency, contrast: contrast)
        Button(action: action) {
            CentraidIconView(
                iconKey: iconKey,
                tint: Surface.ink,
                size: BandMetrics.iconSize,
                strokeWidth: CentraidGeometry.appMarkStroke
            )
            .frame(width: BandMetrics.height, height: BandMetrics.height)
            .contentShape(Circle())
        }
        .buttonStyle(BandPress(inset: 0, paints: !liquid))
        .modifier(BandKeyGround(flat: flat))
        .accessibilityLabel(spoken)
        .accessibilityIdentifier(identifier)
    }
}

/// A round key's ground: the band's glass, or (alone) the flat card disc.
private struct BandKeyGround: ViewModifier {
    let flat: Bool
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        if flat {
            content
                .background(Circle().fill(Surface.card))
                .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                .shadow(color: .black.opacity(scheme == .dark ? 0.5 : 0.08), radius: 10, y: 6)
        } else {
            content.bandGround(Circle(), solid: "bg", interactive: true)
        }
    }
}

/// THE BAND'S PRESS: `bgPress` under the finger, on the pill rung like the
/// plate it sits in, eased on the state-change curve. A ground and not a
/// scale, a dim or an opacity — design/behaviour.md § Controls refuses all three — so the tab stays
/// exactly where it was and only its floor answers.
struct BandPress: ButtonStyle {
    /// How far the pressed ground stands in from the tab's top and bottom, so
    /// it sits inside the plate rather than touching its edges.
    let inset: CGFloat
    /// False for a key on Liquid Glass, whose own glass answers the finger.
    var paints: Bool = true

    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        // THE RESTING GROUND IS THE PLATE'S (`BandGround`), so the style paints only the press.
        let fill: Color = configuration.isPressed && paints ? Surface.fill : .clear
        return configuration.label
            .background(
                Capsule()
                    .fill(fill)
                    .padding(.vertical, inset)
            )
            .animation(
                reduceMotion
                    ? nil
                    : .timingCurve(0.3, 0, 0.4, 1, duration: CentraidGeometry.durationOne / 1000),
                value: configuration.isPressed
            )
    }
}

/// THE BAND'S GROUND, ONCE FOR EVERY BAND (design/mockups/DesignRules.dc.html): the platform's own
/// glass over whatever the page scrolls under it, or the paper it falls back to. This is the ONE
/// place the shell asks which OS it is on; no band, key or bar decides that for itself.
///
/// **iOS 26 AND LATER: REAL LIQUID GLASS** (`.glassEffect`), on floating controls only: the app
/// band's plate, its round keys, the search field and its ✕, and the Photos selection bars.
/// Content (lists, cards, sheets) stays paper. A control that is a key says `interactive` so the
/// glass answers the finger itself; a plate holding several tabs does not, because the press is
/// each tab's. The glass is tinted with the card at the boards' `glass-card` strength (0.85), so
/// rows scrolling under the band blur to colour and never read through it; it draws its own edge
/// and depth, so no hairline or shadow is added.
///
/// **THE FALLBACK IS ONE SIMPLE RULE, NOT A SECOND DESIGN.** iOS 17.5 to 25 has no glass, so the
/// plate is the system's own material (`.thinMaterial`) under the same card tint. Reduce
/// Transparency and Increase Contrast, on any OS, both mean "do not make me read through a blur",
/// so either one puts the plate on `solid` (the token it was always drawn on, which the caller
/// names) and `BandStrip` puts the page colour back under the strip. Either fallback keeps the
/// plate's hairline; glass has no need of one.
struct BandGround<S: InsettableShape>: ViewModifier {
    let shape: S
    /// The token the plate is drawn on when it is not glass.
    let solid: String
    /// A key the glass should answer to the finger (a round key, not a plate of tabs).
    let interactive: Bool

    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.platesOverPhotos) private var overPhotos

    func body(content: Content) -> some View {
        // One structure for every ground: a plate that changes it keeps its field, focus and letters.
        let glass = !overPhotos && BandMetrics.isGlass(reduceTransparency: reduceTransparency, contrast: contrast)
        let tint = BandMetrics.glassTint(scheme)
        if #available(iOS 26, *) {
            // LIQUID GLASS ALONE LETS A BUSY PHOTO READ THROUGH THE PLATE (#1284): the card at the
            // boards' glass opacity under the content keeps every plate as opaque as the boards draw it.
            let effect: Glass = glass ? .regular.tint(tint).interactive(interactive) : .identity
            content
                .background { if glass { shape.fill(tint) } else { solidGround } }
                .overlay { if !glass { hairline } }
                .glassEffect(effect, in: shape)
        } else {
            content
                .background {
                    if glass {
                        shape.fill(.thinMaterial)
                        shape.fill(tint)
                    } else {
                        solidGround
                    }
                }
                .overlay { hairline }
        }
    }

    private var hairline: some View {
        shape.strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline).allowsHitTesting(false)
    }

    private var solidGround: some View {
        shape.fill(Surface.card)
            .shadow(color: overPhotos ? .black.opacity(scheme == .dark ? 0.5 : 0.08) : .clear, radius: 10, y: 6)
    }
}

/// THE BAND'S SHAPES THAT SIT TOGETHER, so on iOS 26 their glass is one family: it is sampled
/// together, and shapes that come within `spacing` of each other morph into one another as they
/// arrive and leave. Before iOS 26 (and wherever glass is off) there is no container and the
/// content is drawn as it is.
struct BandGlassGroup<Content: View>: View {
    let spacing: CGFloat
    @ViewBuilder let content: () -> Content

    var body: some View {
        if #available(iOS 26, *) {
            GlassEffectContainer(spacing: spacing) { content() }
        } else {
            content()
        }
    }
}

/// WHAT THE BAND STANDS ON: nothing under glass, so the content that scrolls
/// beneath the plates shows around and through them; the page colour under the
/// solid fallback, so the strip is the slab it was.
struct BandStrip: ViewModifier {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        content.background {
            if !BandMetrics.isGlass(reduceTransparency: reduceTransparency, contrast: contrast) {
                Surface.page.ignoresSafeArea(edges: .bottom)
            }
        }
    }
}

private struct KeyboardRaisedKey: EnvironmentKey {
    static var defaultValue: Bool { false }
}

extension EnvironmentValues {
    var keyboardRaised: Bool {
        get { self[KeyboardRaisedKey.self] }
        set { self[KeyboardRaisedKey.self] = newValue }
    }
}

private struct BandFloor: ViewModifier {
    @Environment(\.keyboardRaised) private var raised

    func body(content: Content) -> some View {
        content.padding(.bottom, raised ? BandMetrics.keyboardGap : BandMetrics.floorPadding)
    }
}

extension View {
    /// A bar's distance from the screen's edge, or from the keyboard and its suggestions.
    func bandFloor() -> some View { modifier(BandFloor()) }

    /// A band plate's ground, in `shape`: the platform's glass, or `solid` where glass is off.
    /// `interactive` is for a round key, whose glass answers the finger.
    func bandGround<S: InsettableShape>(_ shape: S, solid: String = "bgElev", interactive: Bool = false) -> some View {
        modifier(BandGround(shape: shape, solid: solid, interactive: interactive))
    }

    /// The strip a band stands on (see `BandStrip`).
    func bandStrip() -> some View {
        modifier(BandStrip())
    }
}

/// The plate's geometry, the same measures Compose draws (`BandPolicy` in `BandGeometry.kt`), so
/// the two shells draw one band.
enum BandMetrics {
    /// The card over the glass at the boards' `glass-card` opacity: Liquid Glass refracts more than the
    /// boards' blur, so this is what keeps rows, even at the largest text, from reading through it.
    /// Resolved from the SwiftUI scheme, not the asset's trait: a toolbar over photographs runs dark
    /// traits, and a plate there must stay the room's own card.
    static func glassTint(_ scheme: ColorScheme) -> Color {
        var environment = EnvironmentValues()
        environment.colorScheme = scheme
        return Color(Surface.card.resolve(in: environment)).opacity(0.85)
    }

    /// Glass unless the member asked not to read through a blur, by either of
    /// the two settings that say so: Reduce Transparency, or Increase Contrast.
    static func isGlass(reduceTransparency: Bool, contrast: ColorSchemeContrast) -> Bool {
        !reduceTransparency && contrast != .increased
    }

    /// Whether the plate is REAL Liquid Glass: glass, on an OS that has it. Only a round key asks,
    /// to know whether the glass answers the finger or the pressed ground (`BandPress`) must.
    static func usesLiquidGlass(reduceTransparency: Bool, contrast: ColorSchemeContrast) -> Bool {
        if #available(iOS 26, *) {
            return isGlass(reduceTransparency: reduceTransparency, contrast: contrast)
        }
        return false
    }

    // THE SYSTEM PHOTOS APP'S STRUCTURE AT HOME'S SIZE: a pill whose tabs stand 4
    // in from its edge, 21 from the screen's bottom edge; the mark is the tiles'
    // own 22, the tab what a 22 mark and one label line need.
    /// The page margin, so the band's edges fall on the cards' and the header keys'.
    static let inset: CGFloat = CentraidGeometry.pageMargin
    /// From the screen's BOTTOM EDGE, into the home-indicator zone — see
    /// `floorPadding`.
    static let floor: CGFloat = 21
    static let topGap: CGFloat = 8
    /// The pill rung. Drawn as `Capsule`, which is what a radius past half the
    /// height resolves to.
    static let radius: CGFloat = 999
    /// Between the plate's edge and the tabs, on every side.
    static let platePad: CGFloat = 4
    static let tabMinHeight: CGFloat = 46
    /// The plate, and so the home circle's side: a tab and its pad.
    static let height: CGFloat = tabMinHeight + 2 * platePad
    /// A Home tile's mark, so the band is never drawn heavier than the page.
    static let markSize: CGFloat = 22
    static let iconSize: CGFloat = 22
    /// A tab's column: 5 + mark + 1 + one `band` line (15) + 3 = 46.
    static let tabTop: CGFloat = 5
    static let labelGap: CGFloat = 1
    static let tabBottom: CGFloat = 3
    // THIS SHELL'S OWN: the policy states no gap between the home circle and the
    // plate, nor the search bar's measures.
    /// Between the home circle and the app's plate.
    static let plateGap: CGFloat = 8
    /// How near two glass shapes must come before they melt into one another (`BandGlassGroup`).
    /// Under `plateGap`, so the band's resting shapes stay three and only a shape arriving or
    /// leaving morphs.
    static let groupSpacing: CGFloat = 4
    /// Between tabs inside the plate.
    static let groupGutter: CGFloat = 2
    /// The selection rule's thickness; it is as wide as the mark it marks.
    static let activeRule: CGFloat = 2

    static let searchHeight: CGFloat = 48
    static let searchGlyph: CGFloat = 17
    static let keyboardGap: CGFloat = 8

    /// THE BOTTOM PADDING THAT PUTS THE PLATE `floor` FROM THE SCREEN'S EDGE.
    ///
    /// A band is laid out inside the safe area, whose bottom on a phone with a
    /// home indicator is 34 up. The system's bar sits 21 from the glass, so the
    /// band pads by the difference — negative there, drawing 13 into the
    /// indicator's zone exactly as the system does — and by the whole 21 on a
    /// phone with no indicator.
    @MainActor static var floorPadding: CGFloat {
        #if canImport(UIKit)
        let bottom = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .first(where: \.isKeyWindow)?
            .safeAreaInsets.bottom ?? 0
        return floor - bottom
        #else
        return floor
        #endif
    }
}
