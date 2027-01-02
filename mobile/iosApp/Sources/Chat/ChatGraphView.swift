import SwiftUI

/// ONE GRAPH UNDER ITS SENTENCE (`ChatSleep`, `ChatSpending`), on the ground its widget has. A screen reader
/// hears the figure and one line for the bars. At the accessibility text sizes the bars give room to the
/// words.
struct ChatGraphView: View {
    let graph: Centraid_Core_V1_RoomChatGraph
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var typeSize

    private static let labelsHeight: CGFloat = 22

    private var paint: WidgetPaint { WidgetPaint(ground: graph.ground) }
    private var large: Bool { typeSize.isAccessibilitySize }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            head
            bars.frame(height: barsHeight)
            if !graph.spans.isEmpty { spans }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(paint.ground, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        .accessibilityElement(children: .contain)
    }

    private var barsHeight: CGFloat {
        let drawn: CGFloat = large ? 72 : 124
        return drawn + Self.labelsHeight
    }

    private var head: some View {
        let layout = large
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10))
            : AnyLayout(HStackLayout(alignment: .top, spacing: 8))
        return layout {
            VStack(alignment: .leading, spacing: 3) {
                Text(graph.figure)
                    .kitScaledFont(36, weight: .semibold)
                    .foregroundStyle(paint.text)
                    .lineLimit(1)
                    .minimumScaleFactor(0.5)
                Text(graph.caption)
                    .kitScaledFont(15)
                    .foregroundStyle(paint.soft)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(spoken)
            HStack(spacing: 8) {
                if graph.hasEarlier { arrow(graph.earlier) }
                if graph.hasLater { arrow(graph.later) }
            }
        }
    }

    private var spoken: String {
        let named = "\(graph.figure) \(graph.caption)"
        return graph.a11YLabel.isEmpty ? named : "\(named). \(graph.a11YLabel)"
    }

    private func arrow(_ action: Centraid_Core_V1_RoomAction) -> some View {
        Button { onTap(action.selectorID) } label: {
            CentraidIconView(iconKey: action.icon, tint: paint.text, size: 18)
                .flipsForRightToLeftLayoutDirection(true)
                .frame(width: 44, height: 44)
                .background(paint.panel, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .opacity(action.enabled ? 1 : 0.45)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }

    private var bars: some View {
        let drawn: [DayBar] = graph.bars.map { bar in
            let height: Double? = bar.absent ? nil : Double(bar.heightMilli) / 1000
            return DayBar(value: height, label: bar.label, now: bar.bright)
        }
        let average: Double? = graph.averageMilli == 0 ? nil : Double(graph.averageMilli) / 1000
        return DayBars(
            bars: drawn,
            paint: paint,
            font: .centraid(12),
            strongFont: .centraid(12, weight: .semibold),
            labelHeight: Self.labelsHeight,
            width: barWidth,
            average: average
        )
    }

    private var barWidth: CGFloat {
        switch graph.bars.count {
        case ...6: 36
        case 7: 26
        case 8...12: 18
        default: 7
        }
    }

    private var spans: some View {
        let layout = large ? AnyLayout(VStackLayout(spacing: 2)) : AnyLayout(HStackLayout(spacing: 0))
        return layout {
            ForEach(graph.spans, id: \.selectorID) { span in
                Button { onTap(span.selectorID) } label: {
                    Text(span.label)
                        .kitScaledFont(15, weight: .semibold)
                        .foregroundStyle(span.primary ? paint.ground : paint.text)
                        .frame(maxWidth: .infinity, minHeight: 36)
                        .background(span.primary ? paint.text : Color.clear, in: Capsule())
                        .padding(4)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!span.enabled)
                .accessibilityAddTraits(span.primary ? .isSelected : [])
                .accessibilityIdentifier(span.selectorID)
            }
        }
        .background(paint.panel, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
    }
}
