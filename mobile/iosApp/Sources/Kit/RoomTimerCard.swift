import SwiftUI

struct RoomTimerCard: View {
    let timer: Centraid_Core_V1_RoomTimer
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent
    @ScaledMetric(relativeTo: .title2) private var figure: CGFloat = 24

    private var ends: Date { Date(timeIntervalSince1970: Double(timer.endsAtMs) / 1000) }

    static func left(until ends: Date, at now: Date) -> Int {
        max(0, Int(ends.timeIntervalSince(now).rounded(.up)))
    }

    static func shown(_ seconds: Int) -> String {
        String(format: "%d:%02d", seconds / 60, seconds % 60)
    }

    static func said(_ words: String, _ seconds: Int) -> String {
        let form = DateComponentsFormatter()
        form.unitsStyle = .full
        form.allowedUnits = [.minute, .second]
        form.calendar?.locale = Locale(identifier: "en")
        return words.replacingOccurrences(of: "{time}", with: form.string(from: Double(seconds)) ?? "")
    }

    var body: some View {
        // Counted from before the end, so each step falls on a whole second of what is left.
        TimelineView(.periodic(from: ends.addingTimeInterval(-86_400), by: 1)) { context in
            bar(left: Self.left(until: ends, at: context.date))
        }
    }

    private func bar(left: Int) -> some View {
        VStack(spacing: 0) {
            GeometryReader { proxy in
                let share = min(1, Double(left) / Double(max(1, timer.totalSeconds)))
                Rectangle().fill(accent.fill).frame(width: proxy.size.width * share)
            }
            .frame(height: 4)
            .accessibilityHidden(true)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    words(left: left)
                    Spacer(minLength: 0)
                    keys
                }
                VStack(alignment: .leading, spacing: 8) {
                    words(left: left)
                    keys
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.leading, 18)
            .padding(.trailing, 8)
            .padding(.vertical, 6)
        }
        .background(Surface.card)
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 28, style: .continuous)
                .strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline)
        }
        .shadow(color: .black.opacity(0.12), radius: 12, y: 6)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("room-timer")
        .onChange(of: left == 0, initial: true) { _, over in
            if over { onTap(timer.endedSelectorID) }
        }
    }

    private func words(left: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(timer.label).kitType(.meta).foregroundStyle(Surface.meta)
            Text(Self.shown(left))
                .font(.centraid(figure, weight: .semibold))
                .monospacedDigit()
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .fixedSize()
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Self.said(timer.leftA11Y, left))
    }

    private var keys: some View {
        HStack(spacing: 4) {
            ForEach(timer.keys, id: \.selectorID) { key in
                Button { onTap(key.selectorID) } label: {
                    Text(key.label)
                        .kitType(.key)
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1)
                        .fixedSize()
                        .padding(.horizontal, 10)
                        .frame(minWidth: 52, minHeight: CentraidGeometry.targetMinCoarse)
                        .background(Surface.fill, in: Capsule())
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(key.a11YLabel)
                .accessibilityIdentifier(key.selectorID)
            }
        }
    }
}
