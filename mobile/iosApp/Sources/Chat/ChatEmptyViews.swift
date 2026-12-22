import SwiftUI

/// An empty chat's opening words, leading-aligned in the upper part of the page.
struct ChatGreetingView: View {
    let greeting: Centraid_Core_V1_RoomChatGreeting

    var body: some View {
        VStack(alignment: .center, spacing: 10) {
            Text(greeting.title)
                .multilineTextAlignment(.center)
                .kitScaledFont(26, weight: .semibold)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
            if !greeting.line.isEmpty {
                HStack(spacing: 6) {
                    CentraidIconView(iconKey: "Lock", tint: Surface.meta, size: 12).accessibilityHidden(true)
                    Text(greeting.line).kitScaledFont(13).foregroundStyle(Surface.meta)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .center)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("chat-greeting")
    }
}

/// Questions to start with, a grid of two columns (one at accessibility sizes). A starter with no selector
/// (while Chat is getting ready) is drawn faint and does nothing.
struct ChatStartersView: View {
    let starters: [Centraid_Core_V1_RoomChatStarter]
    let onTap: (String) -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    private var columns: Int { typeSize.isAccessibilitySize ? 1 : 2 }

    var body: some View {
        let rows = stride(from: 0, to: starters.count, by: columns).map { Array(starters[$0 ..< min($0 + columns, starters.count)]) }
        Grid(horizontalSpacing: 8, verticalSpacing: 8) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                GridRow {
                    ForEach(Array(row.enumerated()), id: \.offset) { _, starter in card(starter) }
                    if row.count < columns { Color.clear.gridCellUnsizedAxes([.horizontal, .vertical]) }
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func card(_ starter: Centraid_Core_V1_RoomChatStarter) -> some View {
        let live = !starter.selectorID.isEmpty
        return Button { if live { onTap(starter.selectorID) } } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 7) {
                    Circle().fill(AppAccent(starter.appKey).fill).frame(width: 8, height: 8)
                        .accessibilityHidden(true)
                    Text(starter.title).kitScaledFont(14, weight: .semibold).foregroundStyle(Surface.ink)
                        .multilineTextAlignment(.leading)
                }
                if !starter.meta.isEmpty {
                    Text(starter.meta).kitScaledFont(13).foregroundStyle(Surface.meta).padding(.leading, 15)
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, minHeight: 44, maxHeight: .infinity, alignment: .topLeading)
            .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Surface.line, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .allowsHitTesting(live)
        .opacity(live ? 1 : 0.45)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(live ? .isButton : [])
        .accessibilityIdentifier(live ? starter.selectorID : "chat-starter")
    }
}

/// The model's lifecycle while Chat cannot answer yet: one card directly above the disabled composer.
struct ChatSetupCard: View {
    let setup: Centraid_Core_V1_RoomChatSetup
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var typeSize

    private var hasProgress: Bool { setup.hasProgress }

    var body: some View {
        let heading = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 8))
        return VStack(alignment: .leading, spacing: 10) {
            heading {
                if setup.phase == .checking { KitSpinner(size: 16).accessibilityHidden(true) }
                if setup.phase == .lowStorage {
                    CentraidIconView(iconKey: "AlertCircle", tint: StateColor.amber.text, size: 18).accessibilityHidden(true)
                }
                Text(setup.title).kitScaledFont(16, weight: .semibold).foregroundStyle(Surface.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if !setup.sizeLabel.isEmpty {
                    Text(setup.sizeLabel).kitScaledFont(15).foregroundStyle(Surface.meta)
                }
            }
            if !setup.body.isEmpty {
                Text(setup.body).kitScaledFont(15).lineSpacing(2).foregroundStyle(Surface.ink)
            }
            if hasProgress { progress(setup.progress) }
            if !setup.note.isEmpty {
                Text(setup.note).kitScaledFont(13).foregroundStyle(Surface.meta)
            }
            actions
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).stroke(Surface.border, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("chat-setup")
    }

    private func progress(_ progress: Centraid_Core_V1_RoomChatProgress) -> some View {
        VStack(spacing: 6) {
            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    Capsule().fill(Surface.line)
                    Capsule().fill(Surface.ink)
                        .frame(width: geometry.size.width * CGFloat(min(progress.fractionMilli, 1000)) / 1000)
                }
            }
            .frame(height: 4)
            HStack {
                Text(progress.label)
                Spacer()
                Text(progress.percentLabel)
            }
            .kitScaledFont(13)
            .foregroundStyle(Surface.meta)
        }
        .accessibilityElement(children: .combine)
    }

    private var keys: ChatSetupKeys { .of(phase: setup.phase, actions: setup.actions.count) }

    private func key(_ index: Int, _ action: Centraid_Core_V1_RoomAction) -> some View {
        let first = index == 0
        let outlined = keys == .choice ? !first : keys == .outlinedOnly ? first : first && hasProgress
        let filled = first && !outlined && !hasProgress
        return Button { onTap(action.selectorID) } label: {
            Text(action.label)
                .kitScaledFont(15, weight: .semibold)
                .foregroundStyle(filled ? AppAccent("").onFill : first || outlined ? Surface.ink : Surface.meta)
                .multilineTextAlignment(.center)
                .padding(.horizontal, typeSize.isAccessibilitySize ? 16 : 0)
                .padding(.vertical, typeSize.isAccessibilitySize ? 8 : 0)
                .frame(maxWidth: .infinity, minHeight: first ? 48 : 44)
                .background(Capsule().fill(filled ? AppAccent("").fill : Color.clear))
                .overlay(Capsule().stroke(outlined ? Surface.border : Color.clear, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityIdentifier(action.selectorID)
    }

    @ViewBuilder
    private var actions: some View {
        let all = Array(setup.actions.enumerated())
        Group {
            if keys == .choice {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { ForEach(all, id: \.offset) { key($0.offset, $0.element) } }
                    VStack(spacing: 2) { ForEach(all, id: \.offset) { key($0.offset, $0.element) } }
                }
            } else {
                VStack(spacing: 2) { ForEach(all, id: \.offset) { key($0.offset, $0.element) } }
            }
        }
        .padding(.top, setup.actions.isEmpty ? 0 : 4)
    }
}

/// "A newer model is ready": an offer above the composer while Chat still answers.
struct ChatBannerView: View {
    let banner: Centraid_Core_V1_RoomChatBanner
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(banner.title).kitScaledFont(15, weight: .semibold).foregroundStyle(Surface.ink)
                if !banner.meta.isEmpty { Text(banner.meta).kitType(.meta).foregroundStyle(Surface.meta) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if banner.hasAction {
                Button { onTap(banner.action.selectorID) } label: {
                    Text(banner.action.label)
                        .kitScaledFont(14, weight: .semibold)
                        .foregroundStyle(banner.action.enabled ? AppAccent("").onFill : Surface.meta)
                        .padding(.horizontal, 16)
                        .frame(minHeight: 44)
                        .background(Capsule().fill(banner.action.enabled ? AppAccent("").fill : Surface.border))
                }
                .buttonStyle(.plain)
                .disabled(!banner.action.enabled)
                .accessibilityIdentifier(banner.action.selectorID)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Surface.border, lineWidth: 1))
    }
}
