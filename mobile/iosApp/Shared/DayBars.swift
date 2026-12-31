import SwiftUI
import WidgetKit

/// One bar: `value` runs from 0 to 1, and is nothing for a day without data.
struct DayBar: Codable, Equatable {
    var value: Double?
    var label = ""
    var now = false
}

/// Any number of bars, at most one of them bright, with an optional dashed line for the average.
struct DayBars: View {
    let bars: [DayBar]
    let paint: WidgetPaint
    var font: Font = .caption
    var strongFont: Font = .caption.bold()
    /// 0 leaves the labels out.
    var labelHeight: CGFloat = 0
    var width: CGFloat = 17
    var average: Double?

    var body: some View {
        GeometryReader { space in
            let height = max(0, space.size.height - labelHeight)
            let count = CGFloat(max(bars.count, 1))
            let wide = min(width, max(2, space.size.width / count - 2))
            let gap = count > 1 ? (space.size.width - wide * count) / (count - 1) : 0
            HStack(alignment: .bottom, spacing: gap) {
                ForEach(bars.indices, id: \.self) { i in
                    column(bars[i], wide: wide, height: height, label: labelSide(i, wide: wide))
                }
            }
            .overlay(alignment: .top) {
                if let average {
                    AverageLine().stroke(paint.text, style: StrokeStyle(lineWidth: 1.5, dash: [4, 4]))
                        .frame(height: 1.5)
                        .offset(y: height * (1 - min(max(average, 0), 1)))
                }
            }
        }
        .accessibilityHidden(true)
    }

    /// A label wider than its bar stays over the bars at both ends.
    private func labelSide(_ i: Int, wide: CGFloat) -> Alignment {
        guard wide < 10 else { return .bottom }
        if i == 0 { return .bottomLeading }
        return i == bars.count - 1 ? .bottomTrailing : .bottom
    }

    private func column(_ bar: DayBar, wide: CGFloat, height: CGFloat, label side: Alignment) -> some View {
        let share: CGFloat? = bar.value.map { CGFloat(min(max($0, 0), 1)) }
        let tall: CGFloat = share.map { max(6, height * $0) } ?? 3
        return VStack(spacing: 0) {
            Spacer(minLength: 0)
            RoundedRectangle(cornerRadius: min(wide / 2, 8, tall / 2))
                .fill(bar.now ? paint.accent : paint.bar)
                .opacity(bar.value == nil ? 0.5 : 1)
                .frame(width: wide, height: tall)
                .widgetAccentable(bar.now)
            if labelHeight > 0 {
                Text(bar.label).font(bar.now ? strongFont : font)
                    .foregroundStyle(bar.now ? paint.text : paint.soft)
                    .fixedSize().frame(width: wide, height: labelHeight, alignment: side)
            }
        }
        .frame(width: wide, height: height + labelHeight)
    }
}

private struct AverageLine: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.minX, y: rect.midY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.midY))
        }
    }
}
