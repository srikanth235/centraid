import SwiftUI

/// THE SENTENCE AN ANSWER OPENS WITH (`ChatSleep`, `ChatWhichPicked`): the names in it are links in their
/// app's colour, and the face of the person it is about stands before it.
struct ChatLeadView: View {
    let line: Centraid_Core_V1_RoomRichLine
    var face: Centraid_Core_V1_RoomInitials?
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let stacked = typeSize.isAccessibilitySize
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 14))
        layout {
            if let face {
                RoomMarkView(mark: .with { $0.initials = face }, onTap: { _ in }, size: 56)
            }
            Text(words)
                .kitScaledFont(20, weight: .medium)
                .foregroundStyle(Surface.ink)
                .lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .environment(\.openURL, OpenURLAction { url in
            guard let selector = Self.selector(url) else { return .systemAction }
            onTap(selector)
            return .handled
        })
    }

    private var words: AttributedString {
        var out = AttributedString()
        for span in line.spans {
            var run = AttributedString(span.text)
            if let url = Self.link(span.selectorID) {
                run.link = url
                run.foregroundColor = Surface.ink
                run.underlineStyle = Text.LineStyle(pattern: .solid, color: AppAccent(span.hueKey).text)
                run.font = .kitScaled(20, weight: .semibold, at: typeSize)
            }
            out += run
        }
        return out
    }

    private static func link(_ selector: String) -> URL? {
        guard !selector.isEmpty,
              let encoded = selector.addingPercentEncoding(withAllowedCharacters: .alphanumerics)
        else { return nil }
        return URL(string: "\(KitRichText.scheme):\(encoded)")
    }

    private static func selector(_ url: URL) -> String? {
        guard url.scheme == KitRichText.scheme else { return nil }
        let encoded = url.absoluteString.dropFirst(KitRichText.scheme.count + 1)
        return encoded.removingPercentEncoding
    }
}

/// The items an answer found, as their own app draws them, then "Show more" and "Add something".
struct ChatRowsCard: View {
    let reply: Centraid_Core_V1_RoomChatReply
    let onTap: (String) -> Void

    private var last: Int { reply.rows.count - 1 }
    private var hasKeys: Bool { reply.hasMore || reply.hasAdd }
    private var marked: Bool { reply.rows.contains(where: \.hasMark) }

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(reply.rows.enumerated()), id: \.offset) { index, row in
                RoomRowBlock(row: row, onTap: onTap)
                    .environment(\.rowInCard, index == last && !hasKeys ? .last : .middle)
            }
            if reply.hasMore {
                key(reply.more)
                if reply.hasAdd { KitHairline(inset: 14) }
            }
            if reply.hasAdd { key(reply.add) }
        }
        .environment(\.roomSheetTarget, ChatCard.row)
        .chatCard()
    }

    private func key(_ action: Centraid_Core_V1_RoomAction) -> some View {
        Button { onTap(action.selectorID) } label: {
            HStack(spacing: 12) {
                if marked || !action.icon.isEmpty {
                    CentraidIconView(iconKey: action.icon, tint: Surface.body, size: 20)
                        .opacity(action.icon.isEmpty ? 0 : 1)
                        .frame(width: 32)
                        .accessibilityHidden(true)
                }
                Text(action.label)
                    .kitType(.row)
                    .foregroundStyle(Surface.body)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: ChatCard.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(KitRowPress())
        .disabled(!action.enabled)
        .accessibilityIdentifier(action.selectorID)
    }
}

enum ChatCard {
    static let row: CGFloat = 52
}

extension View {
    func chatCard(radius: CGFloat = 16) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        return background(Surface.card, in: shape)
            .clipShape(shape)
            .overlay(shape.strokeBorder(Surface.line, lineWidth: CentraidGeometry.hairline))
    }
}

/// "Which Ravi?": a tap answers in the same place.
struct ChatFacesView: View {
    let faces: [Centraid_Core_V1_RoomChatFace]
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var typeSize

    private var across: Int {
        if typeSize.isAccessibilitySize { return 1 }
        return faces.count == 3 ? 3 : 2
    }

    var body: some View {
        let column = GridItem(.flexible(), spacing: 10, alignment: .top)
        LazyVGrid(columns: Array(repeating: column, count: across), spacing: 10) {
            ForEach(faces, id: \.selectorID) { face in
                Button { onTap(face.selectorID) } label: { tile(face) }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isButton)
                    .accessibilityIdentifier(face.selectorID)
            }
        }
    }

    private func tile(_ face: Centraid_Core_V1_RoomChatFace) -> some View {
        VStack(spacing: 0) {
            RoomMarkView(mark: .with { $0.initials = face.initials }, onTap: { _ in }, size: 72)
            Text(face.name)
                .kitScaledFont(16, weight: .semibold)
                .foregroundStyle(Surface.ink)
                .padding(.top, 10)
            if !face.detail.isEmpty {
                Text(face.detail).kitScaledFont(14).foregroundStyle(Surface.meta)
            }
        }
        .multilineTextAlignment(.center)
        .padding(.horizontal, 10)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .chatCard(radius: 20)
        .contentShape(Rectangle())
    }
}

/// The page an answer is from, on the same dates; without a selector only where it looked.
struct ChatSourceLine: View {
    let source: Centraid_Core_V1_RoomChatSource
    let onTap: (String) -> Void

    var body: some View {
        if source.selectorID.isEmpty {
            Text(source.text).kitScaledFont(14).foregroundStyle(Surface.meta)
        } else {
            Button { onTap(source.selectorID) } label: { line }
                .buttonStyle(.plain)
                .padding(.vertical, -6)
                .accessibilityIdentifier(source.selectorID)
        }
    }

    private var line: some View {
        HStack(spacing: 8) {
            CentraidIconView(
                iconKey: ChatSourcesView.glyph(source.appKey), tint: AppAccent(source.appKey).text, size: 16, grows: true
            )
            Text(source.text).kitScaledFont(14).foregroundStyle(Surface.body).multilineTextAlignment(.leading)
            CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 13, grows: true)
                .flipsForRightToLeftLayoutDirection(true)
        }
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .contentShape(Rectangle())
    }
}

/// The keys under an answer. A `primary` one narrows the answer now: it is dark, with a cross.
struct ChatButtons: View {
    let buttons: [Centraid_Core_V1_RoomAction]
    let onTap: (String) -> Void

    var body: some View {
        KitWrapLayout(spacing: 8, lineSpacing: 8, constrainToWidth: true) {
            ForEach(buttons, id: \.selectorID) { button in
                Button { onTap(button.selectorID) } label: { face(button) }
                    .buttonStyle(.plain)
                    .disabled(!button.enabled)
                    .accessibilityAddTraits(button.primary ? .isSelected : [])
                    .accessibilityIdentifier(button.selectorID)
            }
        }
    }

    private func face(_ button: Centraid_Core_V1_RoomAction) -> some View {
        let on = button.primary
        let ink = on ? Surface.page : Surface.ink
        return HStack(spacing: 8) {
            if !on, !button.icon.isEmpty {
                CentraidIconView(iconKey: button.icon, tint: ink, size: 16, grows: true)
            }
            Text(button.label)
                .kitScaledFont(15, weight: .semibold)
                .foregroundStyle(ink)
                .multilineTextAlignment(.leading)
            if on, !button.icon.isEmpty {
                CentraidIconView(iconKey: button.icon, tint: ink, size: 14, grows: true)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 4)
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .background(on ? Surface.ink : Color.clear, in: shape)
        .overlay(shape.strokeBorder(on ? Color.clear : Surface.border, lineWidth: 1))
        .contentShape(shape)
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 22, style: .continuous) }
}

/// "A general answer, not from your things. It can be wrong."
struct ChatNoteLine: View {
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 7) {
            CentraidIconView(iconKey: "Sparkle", tint: Surface.meta, size: 16, grows: true)
                .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 3 }
                .accessibilityHidden(true)
            Text(text)
                .kitScaledFont(14)
                .foregroundStyle(Surface.meta)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

/// "Looking in Money…", until the answer is here.
struct ChatLookingLine: View {
    let text: String

    var body: some View {
        HStack(spacing: 7) {
            KitSpinner(size: 14).accessibilityHidden(true)
            Text(text).kitScaledFont(14).foregroundStyle(Surface.meta)
        }
        .frame(minHeight: 28, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("chat-looking")
    }
}
