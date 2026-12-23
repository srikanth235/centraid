import SwiftUI

/// LOCKER'S ONE-TIME CODE (`PartLockerCode.dc.html`): a ring with the seconds remaining, the code in
/// mono, and a green Copy pill. The room plane has no clock, so this counts down from when the
/// block arrived and asks Rust for the next code at zero.
struct RoomLockerCodeBlock: View {
    let code: Centraid_Core_V1_RoomLockerCode
    let onTap: (String) -> Void

    @State private var arrived = Date()
    @ScaledMetric(relativeTo: .title2) private var codeSize: CGFloat = 26
    @ScaledMetric(relativeTo: .subheadline) private var copySize: CGFloat = 14
    @ScaledMetric(relativeTo: .caption2) private var secondsSize: CGFloat = 11
    @ScaledMetric(relativeTo: .caption2) private var ringSize: CGFloat = 36

    var body: some View {
        TimelineView(.periodic(from: arrived, by: 1)) { context in
            card(remaining: secondsLeft(at: context.date))
        }
        .onChange(of: code) { _, _ in arrived = Date() }
    }

    private func card(remaining: Int) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) { content(remaining: remaining) }
            VStack(alignment: .leading, spacing: 12) { content(remaining: remaining) }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .onChange(of: remaining == 0) { _, expired in
            if expired { onTap(code.refreshSelectorID) }
        }
    }

    @ViewBuilder
    private func content(remaining: Int) -> some View {
        ring(remaining: remaining)
        VStack(alignment: .leading, spacing: 2) {
            Text(code.label)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
            Text(code.code)
                .font(.system(size: codeSize, weight: .semibold, design: .monospaced))
                .kerning(2)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(code.a11YLabel)
        Button { onTap(code.copySelectorID) } label: {
            Text(code.copyLabel)
                .font(.system(size: copySize, weight: .semibold))
                .foregroundStyle(StateColor.green.text)
                .padding(.horizontal, 14)
                .frame(minHeight: max(36, copySize * 1.6))
                .background(StateColor.green.tint, in: Capsule())
                .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(code.copySelectorID)
    }

    private func secondsLeft(at date: Date) -> Int {
        let elapsed = Int(date.timeIntervalSince(arrived))
        return max(0, Int(code.secondsLeft) - elapsed)
    }

    private func ring(remaining: Int) -> some View {
        let period = max(1, Double(code.periodSeconds))
        return ZStack {
            Circle().stroke(StateColor.green.tint, lineWidth: 3)
            Circle()
                .trim(from: 0, to: min(1, Double(remaining) / period))
                .stroke(StateColor.green.text, style: StrokeStyle(lineWidth: 3, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Text("\(remaining)")
                .font(.system(size: secondsSize, weight: .bold))
                .monospacedDigit()
                .foregroundStyle(StateColor.green.text)
        }
        .frame(width: ringSize, height: ringSize)
        .accessibilityHidden(true)
    }
}
