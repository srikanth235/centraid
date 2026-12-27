import SwiftUI
import UIKit

/// THE CONFIRM: the machine's `Confirm` (title, the one full sentence the copy
/// table allows, the verb) in a `SheetRoom` the height of its words. **Destructive is
/// the outlined `net` button** over a Cancel word, as PartConfirm draws it; the
/// filled class (stop following) puts Cancel beside a filled red key. Cancel is always
/// there, because a confirm with one way out is not a question.
struct ConfirmSheet: View {

    let title: String
    let bodyText: String
    let warning: String
    let confirmLabel: String
    let confirmSelectorID: String
    let cancelLabel: String
    let cancelSelectorID: String
    let destructive: Bool
    var sideBySide: Bool = false
    let onConfirm: () -> Void
    let onDismiss: () -> Void

    @Environment(\.colorScheme) private var scheme

    init(
        _ confirm: Centraid_Core_V1_Confirm,
        cancelLabel: String = KitWords.CANCEL,
        onConfirm: @escaping () -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.title = confirm.title
        self.bodyText = confirm.body
        self.warning = confirm.warning
        self.confirmLabel = confirm.confirmLabel
        self.confirmSelectorID = "kit-confirm-yes"
        self.cancelLabel = cancelLabel
        self.cancelSelectorID = "kit-confirm-cancel"
        self.destructive = confirm.destructive
        self.onConfirm = onConfirm
        self.onDismiss = onDismiss
    }

    init(
        _ confirm: Centraid_Core_V1_RoomConfirm,
        onConfirm: @escaping () -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.title = confirm.title
        self.bodyText = confirm.body
        self.warning = confirm.warning
        self.confirmLabel = confirm.confirmLabel
        self.confirmSelectorID = confirm.confirmSelectorID
        self.cancelLabel = confirm.cancelLabel
        self.cancelSelectorID = confirm.cancelSelectorID
        self.destructive = confirm.`class` == .outlined || confirm.`class` == .filled
        self.sideBySide = confirm.`class` == .filled
        self.onConfirm = onConfirm
        self.onDismiss = onDismiss
    }

    var body: some View {
        // THE VERB, THEN ITS WAY OUT UNDER IT: the same order as every sheet's answers.
        SheetRoom(
            title: title,
            primary: sideBySide || confirmLabel.isEmpty ? nil : SheetPrimary(
                label: confirmLabel,
                destructive: destructive,
                identifier: confirmSelectorID,
                action: onConfirm
            ),
            // THE WAY OUT IS A TEXT KEY (the Trash and Cancel-event boards): bold, no outline.
            outlines: sideBySide ? [] : [SheetOutline(label: cancelLabel, link: true, ink: true, identifier: cancelSelectorID, action: onDismiss)],
            titleIdentifier: "kit-confirm",
            fit: true
        ) {
            // R4 (#1209): one amber line above the body, for a photograph no backup device holds
            // whole. The member can still delete; nothing else about the confirm changes.
            if !warning.isEmpty {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    CentraidIconView(iconKey: "AlertTriangle", tint: StateColor.amber.text, size: 16)
                        .accessibilityHidden(true)
                    Text(warning)
                        .kitType(.row)
                        .foregroundStyle(StateColor.amber.text)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(12)
                .background(StateColor.amber.tint, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("kit-confirm-warning")
            }
            if !bodyText.isEmpty {
                Text(bodyText)
                    .kitType(.row)
                    .foregroundStyle(Surface.body)
            }
            if sideBySide {
                // CANCEL BESIDE THE FILLED KEY (CalendarStopPhone, PeopleStopContacts), each half the
                // width; one under the other at accessibility sizes.
                KitReflowRow {
                    KitOutlineButton(label: cancelLabel, action: onDismiss)
                        .environment(\.inChoiceStack, true)
                        .accessibilityIdentifier(cancelSelectorID)
                    KitInkButton(
                        label: confirmLabel,
                        destructive: true,
                        filled: true,
                        identifier: confirmSelectorID,
                        action: onConfirm
                    )
                }
                .padding(.top, 8)
            }
        }
        // NO IDENTIFIER ON THE CONTAINER (#1047): one there is handed down to
        // every child and replaced theirs (`kit-destructive`,
        // `kit-confirm-cancel`) even under `.contain`. The sheet is found by
        // its title, which carries `kit-confirm`.
    }
}

/// ONE ROW OF A SHEET OF CHOICES: a mark and a verb, 44pt, the whole row the
/// target. A destructive row is `net` ink, never a red fill.
struct SheetRow: View {
    var iconKey: String = ""
    let label: String
    /// A line of meta under the label ("From a password manager"); the machine's words.
    var detail: String = ""
    /// A figure at the row's end, before the chevron ("2").
    var value: String = ""
    var destructive: Bool = false
    var selected: Bool = false
    /// A row that opens another sheet or page says so with a trailing chevron.
    var chevron: Bool = false
    /// A colour dot in the mark's place (a label wears its colour); the dot replaces the tile.
    var dot: Color? = nil
    var identifier: String = ""
    /// The hairline under the row; the last row of a card draws none.
    var divider: Bool = true
    let onTap: () -> Void

    @Environment(\.isEnabled) private var enabled
    var body: some View {
        let ink = enabled ? (destructive ? StateColor.red.text : Surface.ink) : Surface.meta
        Button(action: onTap) {
            HStack(spacing: 12) {
                if let dot {
                    Circle().fill(dot).frame(width: 10, height: 10)
                        .frame(width: 32, height: 32)
                        .accessibilityHidden(true)
                } else if !iconKey.isEmpty {
                    // THE MARK IS A SMALL TILE in the app's fill with a white glyph; a
                    // destructive row's is the state's red.
                    KitTile(iconKey: iconKey, size: 32, fill: destructive ? StateColor.red.fill : nil)
                        // THE MARK IS DECORATION (#1202): the row's words say what it does.
                        .accessibilityHidden(true)
                }
                VStack(alignment: .leading, spacing: 1) {
                    SheetRowText(text: label, role: KitType.row.role, color: ink)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(label)
                        // A SENTENCE WRAPS, never ends in an ellipsis (the Downloads sheet's choices).
                        .layoutPriority(1)
                    if !detail.isEmpty {
                        SheetRowText(text: detail, role: KitType.meta.role, color: Surface.body)
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(detail)
                    }
                }
                Spacer(minLength: 0)
                if selected {
                    CentraidIconView(iconKey: "Check", tint: Surface.ink, size: 16)
                }
                if !value.isEmpty {
                    Text(value)
                        .kitType(.row)
                        .foregroundStyle(Surface.meta)
                }
                if chevron {
                    CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse + 8)
            .overlay(alignment: .bottom) {
                if divider {
                    KitHairline(inset: KitRowDivider.start(
                        inset: 12,
                        marks: dot != nil || !iconKey.isEmpty ? [32] : []
                    ))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(KitRowPress())
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(identifier.isEmpty ? "kit-sheet-row" : identifier)
    }
}

extension SheetRow {
    init(menuItem item: Centraid_Core_V1_RoomMenuItem, onTap: @escaping (String) -> Void) {
        let opensMenu = !item.submenu.isEmpty
        self.init(
            iconKey: item.icon,
            label: item.label,
            detail: item.secondary,
            value: opensMenu ? "" : item.value,
            destructive: item.destructive,
            selected: item.checked,
            chevron: opensMenu || item.chevron,
            identifier: item.selectorID,
            onTap: { if !opensMenu { onTap(item.selectorID) } }
        )
    }
}

private struct SheetRowText: UIViewRepresentable {
    let text: String
    let role: String
    let color: Color

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    func makeUIView(context: Context) -> UILabel {
        let label = UILabel()
        label.numberOfLines = 0
        label.lineBreakMode = .byWordWrapping
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        label.setContentHuggingPriority(.defaultLow, for: .horizontal)
        label.isAccessibilityElement = false
        label.adjustsFontForContentSizeCategory = true
        return label
    }

    func updateUIView(_ label: UILabel, context: Context) {
        label.text = text
        label.font = Theme.uiFont(role, scheme, dynamicTypeSize)
        label.textColor = UIColor(color)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UILabel, context: Context) -> CGSize? {
        guard let width = proposal.width else { return nil }
        let measured = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        return CGSize(width: min(width, measured.width), height: ceil(measured.height) + 2)
    }
}

/// A SHEET OF CHOICES — a More sheet, a pick. Rows are `SheetRow`s; choosing
/// is the row's own event, so the sheet carries no ink button. **ONE SURFACE** (#1173): the rows
/// stand on the sheet itself, grouped by hairlines, with no card of their own, and the sheet takes
/// the height of its rows (`SheetRoom.fit`), on the system's ground on iOS 26.
struct OptionSheet<Rows: View>: View {
    let title: String
    var status: String = ""
    var head: AnyView?
    let rows: () -> Rows

    init(title: String, status: String = "", head: AnyView? = nil, @ViewBuilder rows: @escaping () -> Rows) {
        self.title = title
        self.status = status
        self.head = head
        self.rows = rows
    }

    var body: some View {
        SheetRoom(title: title, status: status, fit: true, opaqueBackground: true, head: head) {
            // THE LAST ROW'S HAIRLINE FALLS OUTSIDE THE CLIP, so the group never ends on a rule;
            // the row's own inset is taken back so its words stand under the title's.
            VStack(spacing: 0) { rows() }.sheetRowGroup()
        }
    }
}

extension View {
    /// THE ROWS OF A CHOICE SHEET AS ONE GROUP ON THE SHEET: no card of their own. The last row's
    /// hairline falls outside the clip, so the group never ends on a rule, and the row's own inset
    /// is taken back so its words stand under the title's.
    func sheetRowGroup() -> some View {
        padding(.horizontal, -12)
            .padding(.bottom, -1)
            // CLIPPED AT THE FOOT ONLY (#1202): `.clipped()` cut the group at the title's edges, and
            // the first letters of a row ("No location") were shaved off at the largest text.
            .mask(Rectangle().padding(.horizontal, -24))
    }
}
