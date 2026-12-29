import SwiftUI

// THE CONTROLS (design/behaviour.md § Controls).
//
// Chrome is the platform's; content is the kit's. The navigation bar draws its
// own back, title and trailing verb; everything under it is one of these, so
// two apps never draw the same verb two ways. A control here owns its target
// (44), its ink, its stroke and its disabled ink — a screen supplies the words
// and the action and nothing else. A hand-rolled button, chip or check in an
// app is a finding, not a variant.

// MARK: - Icon key

/// A GLYPH THAT DOES ONE THING: a 44 target around an 18 glyph in `text`.
/// `framed` (for a key standing in content, not in a bar) draws a 36 plate on
/// the `md` rung with a `lineStrong` hairline, centred in the target, so it
/// reads as a key and not as decoration.
///
/// Disabled is the `textDisabled` ink on the glyph — never an opacity on the
/// container, which would fade the plate's stroke too and read as absent
/// rather than unavailable.
struct KitIconKey: View {
    let iconKey: String
    let label: String
    var framed: Bool = false
    /// The plate is a circle, as the rooms' icon plates are, and not a rounded square.
    var round: Bool = false
    /// A floating key over content (Home's header): a round plate on the band's ground — Liquid
    /// Glass on iOS 26 — in place of the hairline frame.
    var glass: Bool = false
    /// The glass plate drawn flat: the page's card colour and a hairline, no glass shadow (Home's header keys).
    var flat: Bool = false
    var tint: String = "text"
    /// The glyph is filled in its ink (a toggle that is on).
    var solid: Bool = false
    var identifier: String = ""
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    @Environment(\.roomSheetTarget) private var sheetTarget
    /// THE KEY GROWS WITH THE TEXT (#1202), to at most 1.75 times: Home's search and settings keys
    /// stayed their small size beside text at the largest setting.
    @ScaledMetric(relativeTo: .body) private var scaleBase: CGFloat = 1

    static let mostGrowth: CGFloat = 1.75

    private var factor: CGFloat { min(scaleBase, Self.mostGrowth) }
    private var target: CGFloat { max(sheetTarget ?? 0, CentraidGeometry.targetMinCoarse * factor) }

    var body: some View {
        Button(action: action) {
            ZStack {
                if glass {
                    if flat {
                        Circle()
                            .fill(Surface.card)
                            .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                    } else {
                        Color.clear
                            .frame(width: 40 * factor, height: 40 * factor)
                            .bandGround(Circle(), solid: "bg", interactive: true)
                    }
                } else if framed && round {
                    Circle()
                        .strokeBorder(Theme.color("lineStrong", scheme), lineWidth: CentraidGeometry.hairline)
                        .frame(width: 36 * factor, height: 36 * factor)
                } else if framed {
                    RoundedRectangle(cornerRadius: Theme.radius("md", scheme))
                        .strokeBorder(Theme.color("lineStrong", scheme), lineWidth: CentraidGeometry.hairline)
                        .frame(width: 36 * factor, height: 36 * factor)
                }
                CentraidIconView(
                    iconKey: iconKey,
                    tint: Theme.color(enabled ? tint : Self.disabledToken, scheme),
                    size: 18 * factor,
                    solid: solid
                )
            }
            .frame(width: target, height: target)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }

    fileprivate static let disabledToken = "textDisabled"
}

// MARK: - Link

/// A VERB THAT READS AS WORDS: the `link` ink, no plate. `dense` is the
/// in-row size (`annotLabelOn`); standing alone it is `rung`. The
/// target is 44 either way — a small word is not a small target.
struct KitLink: View {
    let label: String
    var dense: Bool = false
    /// The rung a link standing alone is drawn in: an inline action, or a key under a form's Save.
    var rung: KitType = .action
    /// A link that wears the surrounding page's colour (the words pages' ink) instead of the link blue.
    var tint: Color? = nil
    var identifier: String = ""
    /// The link's whole row is its hit area (a link alone on a row: a tap anywhere along it, which is
    /// also where the row's one accessibility element is activated).
    var fillsRow: Bool = false
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    var body: some View {
        let ink = tint ?? Surface.ink
        Button(action: action) {
            Text(label)
                .centraidType(dense ? "annotLabelOn" : rung.role)
                .foregroundStyle(enabled ? ink : Theme.color("textDisabled", scheme))
                .frame(maxWidth: fillsRow ? .infinity : nil, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
    }
}

// MARK: - Chip

/// THE FACE OF A CHIP, with no button around it, so a `Menu` can wear it.
/// A capsule 32 tall inside a 44 frame. Selected is `bgSunken` + `lineStrong`
/// + `text`, never `accent` — accent is the ink button's alone. The count, when
/// there is one, follows the label in `textFaint`; the chevron says "this opens
/// a choice".
struct KitChipFace: View {
    let label: String
    var count: String = ""
    let selected: Bool
    var chevron: Bool = false
    var trailingIcon: String = ""
    var filled = false

    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        let fill = filled && selected
        let ink = fill ? Surface.page : (enabled ? Theme.color(selected ? "text" : "textSoft", scheme) : Theme.color("textDisabled", scheme))
        let faint = enabled ? Theme.color("textFaint", scheme) : Theme.color("textDisabled", scheme)
        HStack(spacing: 4) {
            // THE BOLD LABEL SETS THE WIDTH, selected or not: a chip must not change size under
            // a tap because its weight did.
            Text(label)
                .centraidType("smallStrong")
                .hidden()
                .overlay {
                    Text(label)
                        .centraidType(selected ? "smallStrong" : "small")
                        .foregroundStyle(ink)
                        .fixedSize()
                }
            if !count.isEmpty {
                Text(count)
                    .centraidType("annotLabel")
                    .monospacedDigit()
                    .foregroundStyle(faint)
            }
            if chevron {
                CentraidIconView(iconKey: "ChevronDown", tint: ink, size: 10)
            }
            if !trailingIcon.isEmpty {
                CentraidIconView(iconKey: trailingIcon, tint: faint, size: 10)
            }
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 32)
        .background(Capsule().fill(fill ? Surface.ink : Theme.color(selected ? "bgSunken" : "bg", scheme)))
        .overlay(
            Capsule().strokeBorder(
                fill ? Color.clear : Theme.color(selected ? "lineStrong" : "line", scheme),
                lineWidth: CentraidGeometry.hairline
            )
        )
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .contentShape(Rectangle())
    }
}

/// A FILTER OR A CHOICE AMONG SEVERAL: People's chip, now the only chip.
/// `spoken` overrides the accessibility label when the visible one is short
/// ("Due" → "Due, 3 people").
struct KitChip: View {
    let label: String
    var count: String = ""
    let selected: Bool
    var chevron: Bool = false
    var filled = false
    var spoken: String = ""
    var identifier: String = ""
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            KitChipFace(label: label, count: count, selected: selected, chevron: chevron, filled: filled)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(spoken.isEmpty ? label : spoken)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

// MARK: - Segmented

/// ONE OF TWO TO FOUR VIEWS OF THE SAME THING, drawn as the boards draw it (HealthMetric,
/// MoneySpending, Settings' appearance): a pale track, the lit segment a white card on it in the
/// `row` rung's semibold, the others `meta`. The two weights share a size, so a tap never reflows
/// the track. The caller places it (centre, margin); `fills` stretches the segments to equal
/// widths across the whole line (Health's four ranges), else it hugs its words. A filling track
/// stacks its segments once the text reflows (`Theme.reflowSize`), so no word is cut.
///
/// THE ONE SEGMENTED CONTROL (#1173): every page draws it through this view, Settings' appearance
/// choice included. Only the band's own plate (Photos' zoom) is a different control.
struct KitSegmented<Key: Hashable>: View {
    let options: [(key: Key, label: String)]
    let selected: Key
    var identifier: String = ""
    var fills = false
    var tinted = false
    /// What a screen reader calls the track.
    var groupLabel = ""
    /// The id a segment carries after the track's own: the label, lower-cased, unless the caller
    /// has a stabler word (a machine key).
    var segmentID: (Key, String) -> String = { _, label in label.lowercased() }
    let onSelect: (Key) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.appAccent) private var accent

    private var stacked: Bool { fills && dynamicTypeSize >= Theme.reflowSize }

    var body: some View {
        // FOUR OR MORE CHOICES STACK TWO TO A ROW (LargeTextHealth): a range picker stays a compact
        // card, so the chart under it is still on screen.
        let layout = stacked
            ? (options.count >= 4
                ? AnyLayout(TwoUpLayout(spacing: 2))
                : AnyLayout(VStackLayout(spacing: 2)))
            : AnyLayout(HStackLayout(spacing: 2))
        layout {
            ForEach(Array(options.enumerated()), id: \.offset) { _, option in
                segment(option.key, option.label)
            }
        }
        // A FILLING TRACK TAKES THE HEIGHT OF ITS TALLEST SEGMENT (#1202, S13): a label too long for its
        // third (a long label on an iPhone SE) wraps whole onto a second line, and the others stand
        // as tall as it, so the lit one is never a short card beside a tall one.
        .fixedSize(horizontal: false, vertical: fills && !stacked)
        .padding(3)
        .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(groupLabel)
        .accessibilityIdentifier(identifier)
    }

    private func segment(_ key: Key, _ label: String) -> some View {
        let active = key == selected
        return Button { onSelect(key) } label: {
            Text(label)
                .kitType(.row)
                .kitStrong(active)
                .foregroundStyle(active ? (tinted ? accent.text : Surface.ink) : Surface.body)
                .lineLimit(fills && !stacked ? 2 : 1)
                .modifier(HoldWhenSharing(holds: !fills || stacked))
                .multilineTextAlignment(.center)
                // ONE SIZE FOR EVERY SEGMENT (#1202): a track that fills gives each the same width
                // and a slim pad, and a label never shrinks alone ("6 months" came out smaller).
                .minimumScaleFactor(fills ? 1 : 0.8)
                .padding(.horizontal, fills ? 4 : 14)
                .frame(
                    maxWidth: fills ? .infinity : nil,
                    minHeight: CentraidGeometry.targetMinCoarse,
                    maxHeight: fills && !stacked ? .infinity : nil
                )
                .background(active ? Surface.chosen : Color.clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier(identifier.isEmpty ? "" : "\(identifier)-\(segmentID(key, label))")
    }
}

/// A track of words that share one row holds at `xxxLarge`, like the band's labels: a third of
/// the width cannot carry "Months" at the largest text and ended "Mon...".
private struct HoldWhenSharing: ViewModifier {
    let holds: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if holds { content.kitHeld() } else { content }
    }
}

// MARK: - Check box

/// WHAT A CHECK SHOWS: `off` an empty outline; `on` an `accent` fill with a
/// check; `mixed` an `accent` fill with a dash (set aside — a task won't-do);
/// `partial` the outline with its left half `accent` (begun, not done).
enum KitCheckState {
    case off, on, mixed, partial
}

/// A CHOICE THAT IS ON OR OFF: a 20 box on the `sm` rung — a `lineStrong`
/// 1.5 outline when off, `accent` fill with a `onAccent` check when on —
/// inside a 44 target. The label is spoken only; the row beside it says the
/// words. `state` adds the two in-between faces (`mixed`, `partial`).
/// `round` draws a circle instead: a task's mark, where the box is a choice's
/// or a subtask's. Disabled is `textDisabled` on the outline and the mark.
struct KitCheckBox: View {
    /// Draws the box in a tile's 32 pt column, so checks, tiles and dots share one left edge.
    static let columnInset: CGFloat = (32 - CentraidGeometry.targetMinCoarse) / 2

    let state: KitCheckState
    let label: String
    var identifier: String = ""
    var round: Bool = false
    var tint: Color?
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    @ScaledMetric(relativeTo: .body) private var textScale: CGFloat = 1

    init(
        state: KitCheckState,
        label: String,
        identifier: String = "",
        round: Bool = false,
        tint: Color? = nil,
        action: @escaping () -> Void
    ) {
        self.state = state
        self.label = label
        self.identifier = identifier
        self.round = round
        self.tint = tint
        self.action = action
    }

    init(checked: Bool, label: String, identifier: String = "", action: @escaping () -> Void) {
        self.init(state: checked ? .on : .off, label: label, identifier: identifier, action: action)
    }

    var body: some View {
        let growth = min(max(textScale, 1), 2)
        let side = 20 * growth
        let target = max(CentraidGeometry.targetMinCoarse, side)
        let radius: CGFloat = round ? side / 2 : Theme.radius("sm", scheme) * growth
        let fill = enabled ? (tint ?? Theme.color("accent", scheme)) : Theme.color("textDisabled", scheme)
        let outline = enabled ? (tint ?? Theme.color("textSoft", scheme)) : Theme.color("textDisabled", scheme)
        let mark = Theme.color(enabled ? "onAccent" : "bg", scheme)
        Button(action: action) {
            ZStack {
                switch state {
                case .on:
                    RoundedRectangle(cornerRadius: radius).fill(fill)
                    CentraidIconView(iconKey: "Check", tint: mark, size: 14, grows: true)
                case .mixed:
                    RoundedRectangle(cornerRadius: radius).fill(fill)
                    Rectangle().fill(mark).frame(width: side / 2, height: 1.5 * growth)
                case .partial:
                    RoundedRectangle(cornerRadius: radius)
                        .fill(fill)
                        .mask(alignment: .leading) { Rectangle().frame(width: side / 2) }
                    RoundedRectangle(cornerRadius: radius).strokeBorder(outline, lineWidth: 1.5)
                case .off:
                    RoundedRectangle(cornerRadius: radius).strokeBorder(outline, lineWidth: 1.5)
                }
            }
            .frame(width: side, height: side)
            .frame(width: target, height: target)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityAddTraits(state == .on || state == .mixed ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

// MARK: - Switch

/// THE SWITCH AS THE BOARDS DRAW IT: a 50 by 30 pill, the ink when on and a grey track (3:1 against the
/// card) when off. The knob is the on-accent colour on the ink and white on the grey. VoiceOver still reads a switch.
private struct KitSwitchStyle: ToggleStyle {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        let on = configuration.isOn
        let track = on
            ? AppAccent.shell.fill
            : Theme.color(scheme == .dark ? "textFaint" : "textGhost", scheme)
        return HStack(spacing: 12) {
            configuration.label
            Spacer(minLength: 8)
            Button { configuration.isOn.toggle() } label: {
                Capsule()
                    .fill(track)
                    .frame(width: 50, height: 30)
                    .overlay(alignment: on ? .trailing : .leading) {
                        Circle().fill(on ? AppAccent.shell.onFill : Color.white).frame(width: 26, height: 26).padding(2)
                    }
                    .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
                    .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: on)
            }
            .buttonStyle(.plain)
            .opacity(enabled ? 1 : 0.4)
            .accessibilityHidden(true)
        }
        .contentShape(Rectangle())
        .onTapGesture { if enabled { configuration.isOn.toggle() } }
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

extension View {
    /// The board's switch: ink when on, a clear grey when off.
    func kitToggle() -> some View {
        toggleStyle(KitSwitchStyle())
    }
}

// MARK: - Root tint

private struct KitRootTint: ViewModifier {
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        content.tint(Theme.color("link", scheme))
    }
}

extension View {
    /// THE ROOT'S TINT: `link` ink, so every platform control (a bar's back
    /// and verbs, a menu, a picker) is on-palette rather than system blue.
    /// Applied once, at the root.
    func kitRootTint() -> some View {
        modifier(KitRootTint())
    }
}

// MARK: - Toolbar

struct ToolbarVerb: View {
    let label: String
    var identifier: String = ""
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(label)
                .kitType(.action)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .headerKeyPlate(words: true)
                // The bar offers a custom item one key's width; a word takes its own, or "Today" reads "T…".
                .fixedSize()
                .dynamicTypeSize(...DynamicTypeSize.large)
        }
        .buttonStyle(.plain)
        .accessibilityShowsLargeContentViewer { Text(label) }
        .accessibilityIdentifier(identifier)
    }
}

/// A GLYPH IN THE NAVIGATION BAR: 18, `text`, on the header key's plate.
struct ToolbarIcon: View {
    let iconKey: String
    let label: String
    var identifier: String = ""
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ToolbarIconFace(iconKey: iconKey)
                .headerKeyPlate()
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }
}

/// THE HEADER KEY'S PLATE, as every board draws it: the card's white, one hairline, no shadow, 44 pt
/// tall and round (a pill when it carries words). The bar's own glass is switched off for these
/// items (`withoutSharedGlass`), so this is the whole key. Over a photograph the band's plate
/// stands in its place.
private struct HeaderKeyPlate: ViewModifier {
    let words: Bool
    @Environment(\.overMedia) private var overMedia

    func body(content: Content) -> some View {
        if let overMedia {
            content.mediaKeyPlate(overMedia, words: words)
        } else {
            content
                .padding(.leading, words ? 10 : 0)
                .padding(.trailing, words ? 14 : 0)
                .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                .background(Capsule().fill(Surface.card))
                .overlay(Capsule().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                .contentShape(Capsule())
        }
    }
}

private struct EdgeOverMedia: ViewModifier {
    @Environment(\.overMedia) private var overMedia

    func body(content: Content) -> some View {
        content.overlay {
            if overMedia != nil {
                Circle().strokeBorder(Color.white.opacity(0.5), lineWidth: 1).allowsHitTesting(false)
            }
        }
    }
}

extension View {
    /// For the solid ink circles: over a photograph a thin light edge keeps a dark key off a dark sky.
    func edgeOverMedia() -> some View { modifier(EdgeOverMedia()) }

    /// A key over a photograph: the band's plate, light on a light page and dark on a dark one.
    func mediaKeyPlate(_ page: ColorScheme, words: Bool = false) -> some View {
        padding(.horizontal, words ? 8 : 0)
            .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
            .bandGround(Capsule())
            .environment(\.platesOverPhotos, true)
            .environment(\.colorScheme, page)
    }

    /// The key's face on its plate (see `HeaderKeyPlate`); `words` gives a label the pill's padding.
    func headerKeyPlate(words: Bool = false) -> some View {
        modifier(HeaderKeyPlate(words: words))
    }
}

extension ToolbarContent {
    /// THE BAR DRAWS NO GLASS BEHIND THIS ITEM (iOS 26): the key is its own plate, so the board's
    /// white and hairline show and the system adds no shadow of its own.
    @ToolbarContentBuilder
    func withoutSharedGlass() -> some ToolbarContent {
        if #available(iOS 26, *) {
            self.sharedBackgroundVisibility(.hidden)
        } else {
            self
        }
    }
}

/// THE BAR GLYPH ALONE, for a `Menu` label.
struct ToolbarIconFace: View {
    let iconKey: String

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        CentraidIconView(iconKey: iconKey, tint: Theme.color("text", scheme), size: 18)
    }
}

// MARK: - In-flight progress

/// A WRITE OR A TRANSFER IN FLIGHT: a small turning ring in `textSoft`, with an
/// optional label beside it in `small` `textSoft`. Loading a screen is a
/// skeleton (`ReadStateView`) — a spinner cannot say what shape is coming, so
/// it is reserved for work that has no shape to draw: a save running, a
/// download starting. The label, when there is one, is the accessibility label;
/// a bare ring says nothing to VoiceOver, so it is named.
struct KitSpinner: View {
    var label: String = ""
    var size: CGFloat = 20

    @Environment(\.colorScheme) private var scheme

    @Environment(\.appAccent) private var accent
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var turning = false

    var body: some View {
        HStack(spacing: 8) {
            ZStack {
                Circle().stroke(Surface.border, lineWidth: 2.5)
                Circle()
                    .trim(from: 0, to: 0.25)
                    .stroke(accent.fill, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                    .rotationEffect(.degrees(turning ? 360 : 0))
                    .animation(
                        reduceMotion ? nil : .linear(duration: 0.9).repeatForever(autoreverses: false),
                        value: turning
                    )
            }
            .frame(width: size, height: size)
            .onAppear { turning = true }
            if !label.isEmpty {
                Text(label)
                    .centraidType("small")
                    .foregroundStyle(Theme.color("textSoft", scheme))
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityHidden(label.isEmpty)
    }
}

/// HOW FAR A TRANSFER HAS GOT, WHEN ANYONE CAN SAY: a 2pt bar on the `sm`
/// rung, `accent` on `bgSunken` — the rule of a progress line, not a control.
/// `fraction` is clamped to 0...1; when nobody can say how far, draw
/// `KitSpinner`, never a bar stuck at zero. `onStage` re-inks it for the photo
/// stage's dark ground (`onStage` on `onStageSoft`), where accent and
/// `bgSunken` would be the wrong palette.
struct KitProgressBar: View {
    /// What is under way, for VoiceOver: the words the bar stands under.
    let label: String
    let fraction: Double
    var onStage: Bool = false
    /// 2 is the rule of a progress line; a status card's bar (Backup's run) is 6.
    var height: CGFloat = 2
    /// A fill that is no token (a bar in a state colour), over the accent.
    var fill: Color? = nil
    var track: Color? = nil

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let clamped = min(max(fraction, 0), 1)
        let shape = RoundedRectangle(cornerRadius: Theme.radius("sm", scheme))
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                shape.fill(track ?? Theme.color(onStage ? "onStageSoft" : "bgSunken", scheme))
                shape
                    .fill(fill ?? Theme.color(onStage ? "onStage" : "accent", scheme))
                    .frame(width: proxy.size.width * clamped)
            }
        }
        .frame(height: height)
        .clipShape(shape)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue("\(Int((clamped * 100).rounded())) percent")
    }
}

/// Children in rows of two, each as wide as half the row.
private struct TwoUpLayout: Layout {
    let spacing: CGFloat

    private func cell(_ width: CGFloat) -> CGFloat { max(0, (width - spacing) / 2) }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        let each = cell(width)
        var height: CGFloat = 0
        for start in stride(from: 0, to: subviews.count, by: 2) {
            let row = subviews[start..<min(start + 2, subviews.count)]
            let tall = row.map { $0.sizeThatFits(ProposedViewSize(width: each, height: nil)).height }.max() ?? 0
            height += tall + (start == 0 ? 0 : spacing)
        }
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let each = cell(bounds.width)
        var y = bounds.minY
        for start in stride(from: 0, to: subviews.count, by: 2) {
            let row = Array(subviews[start..<min(start + 2, subviews.count)])
            let tall = row.map { $0.sizeThatFits(ProposedViewSize(width: each, height: nil)).height }.max() ?? 0
            for (offset, view) in row.enumerated() {
                view.place(
                    at: CGPoint(x: bounds.minX + CGFloat(offset) * (each + spacing), y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: each, height: tall)
                )
            }
            y += tall + spacing
        }
    }
}

/// Children left to right, a new line when the next one would pass the right edge.
struct WrapLayout: Layout {
    var spacing: CGFloat = 8

    private func rows(_ width: CGFloat, _ subviews: Subviews) -> [[Int]] {
        var out: [[Int]] = [[]]
        var used: CGFloat = 0
        for (index, view) in subviews.enumerated() {
            let w = view.sizeThatFits(.unspecified).width
            if used > 0, used + spacing + w > width {
                out.append([])
                used = 0
            }
            used += (used > 0 ? spacing : 0) + w
            out[out.count - 1].append(index)
        }
        return out
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        let lines = rows(width, subviews)
        var height: CGFloat = 0
        for (offset, line) in lines.enumerated() {
            let tall = line.map { subviews[$0].sizeThatFits(.unspecified).height }.max() ?? 0
            height += tall + (offset > 0 ? spacing : 0)
        }
        return CGSize(width: proposal.width ?? 0, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for line in rows(bounds.width, subviews) {
            var x = bounds.minX
            let tall = line.map { subviews[$0].sizeThatFits(.unspecified).height }.max() ?? 0
            for index in line {
                let size = subviews[index].sizeThatFits(.unspecified)
                subviews[index].place(at: CGPoint(x: x, y: y), anchor: .topLeading, proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += tall + spacing
        }
    }
}

// MARK: - Keyboard toolbar

/// THE KEYBOARD TOOLBAR every app shares (Notes and Docs' formatting keys, Reminders' add-row keys):
/// one floating capsule of 44 pt icon keys just above the keyboard, or above the home indicator
/// without one. The screen chooses the actions; the capsule ends with the key that hides the keyboard,
/// while there is one to hide. Its margins leave eight 44 pt keys room on the narrowest phone, 375 pt.
struct KitKeyboardToolbar<Item, Key: View>: View {
    let items: [Item]
    var hideIdentifier = "keyboard-hide"
    var hides = true
    @ViewBuilder var key: (Item) -> Key

    private var hide: some View {
        KitKeyboardKey(iconKey: "KeyboardHide", tint: Surface.ink, label: KitWords.NOTE_HIDE_KEYBOARD, identifier: hideIdentifier) {
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        }
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    if index > 0 { Spacer(minLength: 0) }
                    key(item)
                }
                if hides {
                    Spacer(minLength: 0)
                    hide
                }
            }
            HStack(spacing: 0) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 0) {
                        ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                            key(item)
                        }
                    }
                }
                if hides { hide }
            }
        }
        .padding(.horizontal, 3)
        .padding(.vertical, 2)
        .background(Surface.card, in: Capsule())
        .overlay(Capsule().strokeBorder(Surface.border, lineWidth: 1))
        .shadow(color: .black.opacity(0.08), radius: 8, y: 2)
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
    }
}

/// How much of the page's foot its own toolbar takes, so the page's message stands above it.
struct PageToolbarHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

extension View {
    /// Tell the page how much room to keep clear below a status message.
    func pageToolbar() -> some View {
        background {
            GeometryReader { Color.clear.preference(key: PageToolbarHeight.self, value: $0.size.height) }
        }
    }
}

/// One key of the keyboard toolbar: a 17 pt glyph in a 44 pt target.
struct KitKeyboardKey: View {
    let iconKey: String
    var tint: Color = Surface.ink
    let label: String
    let identifier: String
    var selected = false
    var enabled = true
    let press: () -> Void

    var body: some View {
        Button(action: press) {
            KitKeyboardGlyph(iconKey: iconKey, tint: enabled ? tint : Theme.adaptive("textDisabled"))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

struct KitKeyboardGlyph: View {
    let iconKey: String
    var tint: Color = Surface.ink

    var body: some View {
        CentraidIconView(iconKey: iconKey, tint: tint, size: 17)
            .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
    }
}
