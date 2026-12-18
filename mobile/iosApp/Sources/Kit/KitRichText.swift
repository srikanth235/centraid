import SwiftUI

struct KitEditProse: ViewModifier {
    let lines: [Centraid_Core_V1_RoomRichLine]
    let label: String
    let edit: () -> Void

    func body(content: Content) -> some View {
        if lines.contains(where: { line in
            line.kind == .check || line.spans.contains { !$0.selectorID.isEmpty }
        }) {
            // A button label would swallow the independent checkbox and inline link actions.
            content
                .contentShape(Rectangle())
                .onTapGesture(perform: edit)
                .accessibilityElement(children: .contain)
                .accessibilityLabel(label)
                .accessibilityAddTraits(.isButton)
                .accessibilityAction(.default) { edit() }
        } else {
            Button(action: edit) {
                content.contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }
}

/// THE ONE MARKDOWN VIEW. Rust reads the text into lines of typed spans (`kit::rich_text`); this
/// draws them: headings, lists, live checkboxes, emphasis, code, and `[[links]]` as chips in the
/// colour of the app they open (a person's as a mention, a title nothing carries in red).
struct KitRichText: View {
    let lines: [Centraid_Core_V1_RoomRichLine]
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                lineView(line)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .environment(\.openURL, OpenURLAction { url in
            guard url.scheme == Self.scheme,
                  let id = url.absoluteString
                    .dropFirst(Self.scheme.count + 1)
                    .removingPercentEncoding,
                  !id.isEmpty
            else { return .systemAction }
            onTap(id)
            return .handled
        })
    }

    @ViewBuilder
    private func lineView(_ line: Centraid_Core_V1_RoomRichLine) -> some View {
        switch line.kind {
        case .heading:
            words(line, strong: line.level > 2)
                .kitType(line.level <= 2 ? .section : .row)
                .foregroundStyle(Surface.ink)
                .padding(.top, 6)
                .accessibilityAddTraits(.isHeader)
        case .bullet, .numbered:
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(line.kind == .numbered ? line.marker : "•")
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                words(line).kitType(.row).foregroundStyle(Surface.ink)
            }
            .padding(.leading, CGFloat(line.depth) * 20)
        case .check:
            checkLine(line)
        case .quote:
            HStack(spacing: 10) {
                Rectangle().fill(Surface.line).frame(width: 3)
                words(line).kitType(.row).foregroundStyle(Surface.body)
            }
            .fixedSize(horizontal: false, vertical: true)
        case .blank:
            Color.clear.frame(height: 6)
        default:
            words(line).kitType(.row).foregroundStyle(Surface.ink)
        }
    }

    private func checkLine(_ line: Centraid_Core_V1_RoomRichLine) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Button {
                if !line.toggleSelectorID.isEmpty { onTap(line.toggleSelectorID) }
            } label: {
                ZStack {
                    if line.done {
                        Circle().fill(accent.fill)
                        CentraidIconView(iconKey: "Check", tint: accent.onFill, size: 12)
                    } else {
                        Circle().strokeBorder(Surface.meta, lineWidth: 1.6)
                    }
                }
                .frame(width: 22, height: 22)
                .frame(width: CentraidGeometry.targetMinFine, height: CentraidGeometry.targetMinFine)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(line.toggleSelectorID.isEmpty)
            .padding(.vertical, -(CentraidGeometry.targetMinFine - 22) / 2)
            .padding(.horizontal, -(CentraidGeometry.targetMinFine - 22) / 2)
            .accessibilityLabel(line.a11YLabel)
            .accessibilityAddTraits(.isToggle)
            .modifier(OptionalIdentifier(identifier: line.toggleSelectorID))

            words(line)
                .kitType(.row)
                .foregroundStyle(line.done ? Surface.meta : Surface.ink)
                .accessibilityHidden(true)
        }
        .padding(.vertical, 6)
        .padding(.leading, CGFloat(line.depth) * 20)
    }

    private func words(_ line: Centraid_Core_V1_RoomRichLine, strong: Bool = false) -> some View {
        let tint = line.spans
            .first { !$0.selectorID.isEmpty }
            .map { AppAccent($0.hueKey).text } ?? Surface.ink
        return Self.text(line.spans, strong: strong, displayScale: displayScale)
            .tint(tint)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    static let scheme = "centraid-rich"

    /// A line whose people mentions lead with a person glyph on the chip's tint: the glyph is an image
    /// inside the text, so the line is concatenated from runs that each keep their own colour.
    @MainActor
    static func text(
        _ spans: [Centraid_Core_V1_RoomRichSpan],
        strong: Bool,
        displayScale: CGFloat
    ) -> Text {
        var out = Text("")
        var run: [Centraid_Core_V1_RoomRichSpan] = []
        func flush() {
            if !run.isEmpty {
                out = out + Text(attributed(run, strong: strong))
                run.removeAll()
            }
        }
        for span in spans {
            if span.kind == .mention, !span.hueKey.isEmpty {
                flush()
                let accent = AppAccent(span.hueKey)
                let glyph = ZStack {
                    Rectangle().fill(accent.tint ?? Surface.fill)
                    CentraidIconView(iconKey: "User", tint: accent.text, size: 14)
                }
                .frame(width: 22, height: 22)
                let renderer = ImageRenderer(content: glyph)
                renderer.scale = displayScale
                if let image = renderer.uiImage {
                    out = out + Text(Image(uiImage: image)).baselineOffset(-4)
                }
            }
            run.append(span)
        }
        flush()
        return out
    }

    static func attributed(
        _ spans: [Centraid_Core_V1_RoomRichSpan],
        strong: Bool = false
    ) -> AttributedString {
        let semibold = Font.custom(
            centraidTypeFaces["sans"]?[600] ?? "InstrumentSans-SemiBold",
            size: CentraidScale.rowSize,
            relativeTo: .body
        )
        var out = AttributedString()
        for span in spans {
            var intent: InlinePresentationIntent = []
            if span.italic { intent.insert(.emphasized) }
            switch span.kind {
            case .code:
                var run = AttributedString(span.text)
                run.font = .system(.callout, design: .monospaced)
                run.inlinePresentationIntent = intent
                run.backgroundColor = Surface.fill
                out += run
            case .link, .mention, .missing, .trashed:
                let chipAccent = AppAccent(span.hueKey)
                var run = AttributedString("\u{00A0}\(span.text)\u{00A0}")
                run.font = semibold
                run.inlinePresentationIntent = intent
                if span.kind == .missing {
                    run.foregroundColor = StateColor.red.text
                    run.backgroundColor = StateColor.red.tint
                } else if span.kind == .trashed {
                    run.foregroundColor = Surface.meta
                    run.backgroundColor = Surface.fill
                } else if span.hueKey.isEmpty {
                    run.foregroundColor = Surface.ink
                    run.backgroundColor = Surface.fill
                } else {
                    run.foregroundColor = chipAccent.text
                    run.backgroundColor = chipAccent.tint ?? Surface.fill
                }
                if !span.selectorID.isEmpty,
                   let encoded = span.selectorID.addingPercentEncoding(withAllowedCharacters: .alphanumerics),
                   let url = URL(string: "\(scheme):\(encoded)") {
                    run.link = url
                }
                out += run
            case .added:
                var run = AttributedString(span.text)
                if span.bold || strong { run.font = semibold }
                run.inlinePresentationIntent = intent
                run.backgroundColor = StateColor.green.tint
                run.foregroundColor = StateColor.green.text
                out += run
            case .removed:
                var run = AttributedString(span.text)
                if span.bold || strong { run.font = semibold }
                run.inlinePresentationIntent = intent
                run.strikethroughStyle = .single
                run.foregroundColor = Surface.meta
                out += run
            default:
                var run = AttributedString(span.text)
                if span.bold || strong { run.font = semibold }
                run.inlinePresentationIntent = intent
                out += run
            }
        }
        return out
    }
}
