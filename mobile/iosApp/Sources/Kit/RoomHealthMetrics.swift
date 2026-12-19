import SwiftUI

/// Health's metric cards (`PartHealthMetrics`): wide cards with the week's spark bars, then small
/// tiles two to a row; one to a row at the largest text sizes.
struct RoomHealthMetricsBlock: View {
    let metrics: Centraid_Core_V1_RoomHealthMetrics
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var wide: [Centraid_Core_V1_RoomHealthMetric] { metrics.metrics.filter(\.wide) }
    private var small: [Centraid_Core_V1_RoomHealthMetric] { metrics.metrics.filter { !$0.wide } }
    private var smallCardColumns: Int { dynamicTypeSize >= Theme.reflowSize ? 1 : 2 }

    var body: some View {
        VStack(spacing: 8) {
            ForEach(Array(wide.enumerated()), id: \.offset) { _, metric in
                RoomHealthMetricCard(metric: metric, onTap: onTap)
            }
            VStack(spacing: 8) {
                ForEach(Array(stride(from: 0, to: small.count, by: smallCardColumns)), id: \.self) { index in
                    HStack(alignment: .top, spacing: 8) {
                        RoomHealthMetricCard(metric: small[index], onTap: onTap)
                        if smallCardColumns == 2, index + 1 < small.count {
                            RoomHealthMetricCard(metric: small[index + 1], onTap: onTap)
                        } else if smallCardColumns == 2 {
                            Spacer(minLength: 0)
                        }
                    }
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin - 4)
        .padding(.vertical, 4)
    }
}

private struct RoomHealthMetricCard: View {
    let metric: Centraid_Core_V1_RoomHealthMetric
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .footnote) private var glyphSide: CGFloat = 14

    private var accent: AppAccent { AppAccent("health") }

    private var head: some View {
        let stacked = dynamicTypeSize >= Theme.reflowSize
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(spacing: 6))
        return layout {
            HStack(spacing: 6) {
                if !metric.icon.isEmpty {
                    CentraidIconView(iconKey: metric.icon, tint: accent.text, size: min(glyphSide + (metric.wide ? 2 : 0), 32))
                }
                Text(metric.label)
                    .kitType(.meta)
                    .kitStrong(!metric.icon.isEmpty)
                    .foregroundStyle(metric.icon.isEmpty || metric.plainLabel ? Surface.meta : accent.text)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !stacked { Spacer(minLength: 4) }
            if metric.wide, !metric.when.isEmpty {
                Text(metric.when)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var figure: some View {
        KitWrapLayout(spacing: 4, lineSpacing: 2) { parts }
    }

    @ViewBuilder private var parts: some View {
        if !metric.valueParts.isEmpty {
            ForEach(Array(metric.valueParts.enumerated()), id: \.offset) { _, part in
                if part.unit {
                    Text(part.text)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                } else {
                    Text(part.text)
                        .kitType(metric.wide ? .title : .section)
                        .kitStrong()
                        .monospacedDigit()
                        .foregroundStyle(Surface.ink)
                }
            }
        } else {
            Text(metric.value)
                .kitType(metric.wide ? .title : .section)
                .kitStrong()
                .monospacedDigit()
                .foregroundStyle(Surface.ink)
        }
        if !metric.unit.isEmpty {
            Text(metric.unit)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
        }
    }

    private var line: some View {
        Text(metric.wide || metric.when.isEmpty ? metric.typical : metric.when)
            .kitType(.meta)
            .foregroundStyle(metric.good ? StateColor.green.text : Surface.meta)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var spark: some View {
        HStack(alignment: .bottom, spacing: 4) {
            ForEach(Array(metric.sparkBp.enumerated()), id: \.offset) { index, bp in
                let last = index == metric.sparkBp.count - 1
                Capsule()
                    .fill(last ? accent.fill : Surface.border)
                    .frame(width: 7, height: bp < 0 ? 3 : max(3, 40 * CGFloat(bp) / 10_000))
            }
        }
        .frame(height: 40, alignment: .bottom)
        .accessibilityHidden(true)
    }

    var body: some View {
        let stacked = dynamicTypeSize >= Theme.reflowSize
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(alignment: .bottom, spacing: 8))
        return VStack(alignment: .leading, spacing: 0) {
            Button { onTap(metric.selectorID) } label: {
                VStack(alignment: .leading, spacing: 6) {
                    head
                    layout {
                        VStack(alignment: .leading, spacing: 2) {
                            figure
                            if !metric.typical.isEmpty || !metric.when.isEmpty { line }
                        }
                        if !stacked { Spacer(minLength: 8) }
                        if metric.wide, !metric.sparkBp.isEmpty { spark }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.top, 12)
                .padding(.bottom, metric.note.isEmpty ? 12 : 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(metric.selectorID.isEmpty)
            .modifier(RoomOptionalA11y(label: metric.note.isEmpty ? "" : metric.a11YLabel))
            .accessibilityIdentifier(metric.selectorID)
            if !metric.note.isEmpty {
                HStack(alignment: .center, spacing: 12) {
                    Text(metric.note)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .accessibilityHidden(!metric.a11YLabel.isEmpty)
                    Spacer(minLength: 4)
                    if metric.hasTake {
                        Button { onTap(metric.take.selectorID) } label: {
                            Text(metric.take.label)
                                .kitType(.meta)
                                .kitStrong()
                                .foregroundStyle(accent.text)
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier(metric.take.selectorID)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 12)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
    }
}
