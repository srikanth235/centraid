import SwiftUI

struct RoomMonthBlock: View {
    let month: Centraid_Core_V1_RoomMonth
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var size

    private static let columns = Array(repeating: GridItem(.flexible(minimum: 0), spacing: 0), count: 7)

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            heading
            LazyVGrid(columns: Self.columns, spacing: 0) {
                ForEach(Array(month.weekdays.enumerated()), id: \.offset) { _, letter in
                    Text(letter)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .lineLimit(1)
                        .minimumScaleFactor(0.5)
                        .accessibilityHidden(true)
                }
                ForEach(0..<Int(month.lead), id: \.self) { _ in Color.clear.frame(height: 1) }
                ForEach(Array(month.days.enumerated()), id: \.offset) { _, day in
                    RoomMonthDayCell(day: day, onTap: onTap)
                }
            }
            if !month.legend.isEmpty {
                KitWrapLayout(spacing: 16, lineSpacing: 4) {
                    ForEach(Array(month.legend.enumerated()), id: \.offset) { _, key in
                        HStack(spacing: 6) {
                            RoomDayMarkShape(mark: key.mark).frame(width: 14, height: 14)
                            Text(key.label).kitType(.meta).foregroundStyle(Surface.meta)
                        }
                    }
                }
                .accessibilityHidden(true)
                .padding(.horizontal, 6)
                .padding(.top, 6)
            }
        }
        .padding(.horizontal, 8)
        .padding(.top, 4)
        .padding(.bottom, 12)
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 8)
        .padding(.bottom, 12)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("block-month")
    }

    private var heading: some View {
        // At the largest text a month's name needs the whole width, so its keys go under it.
        let layout = size >= Theme.reflowSize
            ? AnyLayout(VStackLayout(alignment: .trailing, spacing: 0))
            : AnyLayout(HStackLayout(spacing: 0))
        return layout {
            Text(month.title)
                .kitType(.section)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: 0) {
                if month.hasEarlier { step(month.earlier) }
                if month.hasLater { step(month.later) }
            }
        }
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .padding(.leading, 6)
    }

    private func step(_ key: Centraid_Core_V1_RoomAction) -> some View {
        Button { onTap(key.selectorID) } label: {
            CentraidIconView(iconKey: key.icon, tint: Surface.ink, size: 18)
                .flipsForRightToLeftLayoutDirection(true)
                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(key.label)
        .accessibilityIdentifier(key.selectorID)
    }
}

private struct RoomDayMarkShape: View {
    let mark: Centraid_Core_V1_RoomDayMark

    @Environment(\.appAccent) private var accent

    var body: some View {
        switch mark {
        case .filled:
            Circle().fill(accent.fill)
        case .dashed:
            Circle().strokeBorder(accent.fill, style: StrokeStyle(lineWidth: 1.6, dash: [3, 3]))
        default:
            Color.clear
        }
    }
}

private struct RoomMonthDayCell: View {
    let day: Centraid_Core_V1_RoomMonthDay
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent

    private var plainToday: Bool { day.today && day.mark == .unspecified }

    private var ink: Color {
        if plainToday { return AppAccent.shell.onFill }
        return day.mark == .filled ? accent.onFill : Surface.ink
    }

    var body: some View {
        if day.selectorID.isEmpty {
            face
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(day.a11YLabel)
        } else {
            Button { onTap(day.selectorID) } label: { face }
                .buttonStyle(.plain)
                .accessibilityLabel(day.a11YLabel)
                .accessibilityIdentifier(day.selectorID)
        }
    }

    private var face: some View {
        Text(day.label)
            .kitType(.row)
            .fontWeight(day.today ? .bold : nil)
            .monospacedDigit()
            .foregroundStyle(ink)
            .lineLimit(1)
            .minimumScaleFactor(0.4)
            .padding(4)
            .frame(width: 36, height: 36)
            .background {
                if plainToday {
                    Circle().fill(AppAccent.shell.fill)
                } else {
                    RoomDayMarkShape(mark: day.mark)
                }
            }
            .overlay {
                if day.today, !plainToday {
                    Circle().strokeBorder(AppAccent.shell.fill, lineWidth: 2).padding(-3)
                }
            }
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
    }
}
