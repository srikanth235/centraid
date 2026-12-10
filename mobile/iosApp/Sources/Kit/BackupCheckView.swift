import SwiftUI

/// CHECK MY BACKUP (#1188, B6): a page pushed from Backup's Recovery section. Every word and the
/// bar's fraction are the state's: the intro, one block per device (what was found, then how), a
/// determinate bar while a check runs, and the status line at the foot. A tap sends an event; a
/// pop is the shell's. Same selector ids as the Compose page.
struct BackupCheckView: View {
    let state: Centraid_Core_V1_BackupCheckState
    let send: (Centraid_Core_V1_BackupCheckEvent) -> Void
    let onBack: () -> Void

    private var shown: [String] { BackupCheckControls.shown(state) }

    var body: some View {
        PushedPage(
            title: state.title,
            parentTitle: state.backLabel,
            onBack: onBack,
            meta: ""
        ) {
            EmptyView()
        } content: {
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        Text(state.intro)
                            .kitType(.row)
                            .foregroundStyle(Surface.meta)
                            .accessibilityIdentifier(BackupCheckControls.intro)
                        if shown.contains(BackupCheckControls.heading) {
                            Text(state.heading)
                                .kitType(.group)
                                .foregroundStyle(Surface.meta)
                                .padding(.leading, 4)
                                .padding(.bottom, -6)
                                .accessibilityAddTraits(.isHeader)
                                .accessibilityIdentifier(BackupCheckControls.heading)
                        }
                        if !state.rows.isEmpty {
                            VStack(spacing: 0) {
                                ForEach(state.rows, id: \.gatewayID) { row in
                                    if state.running {
                                        RunningCheckRow(row: row, fraction: Double(state.fraction))
                                    } else {
                                        CheckRowView(row: row)
                                    }
                                }
                            }
                            .kitCard()
                            .clipShape(RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
                        }
                        if let tag = BackupCheckControls.actionTag(state) {
                            let stop = tag == BackupCheckControls.stop
                            Button {
                                var event = Centraid_Core_V1_BackupCheckEvent()
                                if stop { event.stop = .init() } else { event.start = .init() }
                                send(event)
                            } label: {
                                Text(state.actionLabel)
                                    .kitType(.row)
                                    .kitStrong()
                                    .foregroundStyle(Surface.ink)
                                    .frame(maxWidth: .infinity, minHeight: 44)
                                    .background(AppAccent.shell.tint ?? Surface.fill, in: KitPillShape())
                                    .contentShape(KitPillShape())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(tag)
                        }
                        if shown.contains(BackupCheckControls.backUpNow) {
                            Button {
                                var event = Centraid_Core_V1_BackupCheckEvent()
                                event.backUpNow = .init()
                                send(event)
                            } label: {
                                Text(state.backUpNowLabel)
                                    .kitType(.row)
                                    .kitStrong()
                                    .foregroundStyle(Surface.ink)
                                    .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(BackupCheckControls.backUpNow)
                        }
                    }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.top, 4)
                }
                StatusLineView(status: state.status, identifier: "backup-check-status")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("backup-check")
    }
}

private struct CheckRowView: View {
    let row: Centraid_Core_V1_BackupCheckRow

    private var ink: Color {
        switch BackupCheckControls.ink(row.tone) {
        case "bad": return StateColor.red.text
        case "ok": return Surface.ink
        default: return Surface.meta
        }
    }

    private var mark: some View {
        let tone = BackupCheckControls.ink(row.tone)
        let fill: Color = tone == "bad" ? StateColor.red.fill : tone == "ok" ? StateColor.green.fill : Surface.meta
        return ZStack {
            RoundedRectangle(cornerRadius: 8, style: .continuous).fill(fill)
            if tone == "quiet" {
                Capsule().fill(.white).frame(width: 12, height: 2)
            } else {
                CentraidIconView(iconKey: tone == "bad" ? "X" : "Check", tint: .white, size: 14)
            }
        }
        .frame(width: 32, height: 32)
        .accessibilityHidden(true)
    }

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            mark
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name).kitType(.row).foregroundStyle(Surface.ink)
                if !row.line.isEmpty { Text(row.line).kitType(.meta).foregroundStyle(ink) }
                if !row.detail.isEmpty { Text(row.detail).kitType(.meta).foregroundStyle(Surface.meta) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(BackupCheckControls.rowTag(row.gatewayID))
    }
}

private struct RunningCheckRow: View {
    let row: Centraid_Core_V1_BackupCheckRow
    let fraction: Double

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(row.name).kitType(.row).foregroundStyle(Surface.ink)
                    Spacer(minLength: 8)
                    Text(row.detail).kitType(.meta).foregroundStyle(Surface.meta)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name).kitType(.row).foregroundStyle(Surface.ink)
                    Text(row.detail).kitType(.meta).foregroundStyle(Surface.meta)
                }
            }
            KitProgressBar(fraction: fraction, height: 6)
                .accessibilityIdentifier(BackupCheckControls.bar)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(BackupCheckControls.rowTag(row.gatewayID))
    }
}
