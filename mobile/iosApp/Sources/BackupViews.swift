import SwiftUI

// THE BACKUP PAGE (`backup.home`): one status card, then What's backed up, Backup device, Recovery and
// the way to Backup options, which is its own page. Home's half of the backup is the vault lockup's
// status line (`VaultHeader`).
//
// **THESE VIEWS DECIDE NOTHING** (R-1047-K1). Every sentence, the status card and its one button,
// each row's words, the rules and what the last act did arrive in `BackupHomeState`. A view that needs one
// the state does not carry has a gap in the screen (`crates/screens/src/backup`), never a
// computation here. What is the view's is pushing the routes the state carries and the one local
// choice of whether the rule's sentences are open. The Android twin is `BackupScreens.kt`.

/// THE BACKUP PAGE.
/// What "Use this phone instead" sends (#1301). Dismissing the ask by Cancel, a swipe or Back is
/// one answer, `declined`; nothing but Continue sends `confirmed`.
enum BackupUsePhone {
    static var pressed: Centraid_Core_V1_BackupHomeEvent {
        var event = Centraid_Core_V1_BackupHomeEvent()
        event.usePhonePressed = .init()
        return event
    }

    static var confirmed: Centraid_Core_V1_BackupHomeEvent {
        var event = Centraid_Core_V1_BackupHomeEvent()
        event.usePhoneConfirmed = .init()
        return event
    }

    static var declined: Centraid_Core_V1_BackupHomeEvent {
        var event = Centraid_Core_V1_BackupHomeEvent()
        event.usePhoneCancelled = .init()
        return event
    }
}

struct BackupHomeView: View {
    let state: Centraid_Core_V1_BackupHomeState
    @ObservedObject var shell: ShellModel
    let send: (Centraid_Core_V1_BackupHomeEvent) -> Void
    /// Push a route the state carries: pairing another backup device (`add_destination`) and the
    /// recovery key (`key_show`).
    let open: (Centraid_Core_V1_Route) -> Void
    /// Pops a device's own page (back, and after Forget).
    var onBack: () -> Void = {}
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .title3) private var markScale: CGFloat = 1
    @State private var confirmingForget = false

    private func event(_ build: (inout Centraid_Core_V1_BackupHomeEvent) -> Void) -> Centraid_Core_V1_BackupHomeEvent {
        var event = Centraid_Core_V1_BackupHomeEvent()
        build(&event)
        return event
    }

    var body: some View {
        // THE READ IS THE KIT'S PAGE STATE (#1185): loading, failure with Retry, and the page under the
        // one sentence a refresh that failed leaves.
        PageReadStateView(
            page: state.page,
            onRetry: { send(event { $0.retry = .init() }) }
        ) {
            if case let .data(data)? = state.body {
                page(data)
            }
        }
    }

    private func page(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if model.close { return AnyView(Color.clear.onAppear { onBack() }) }
        if model.hasDevice { return AnyView(devicePage(model)) }
        return AnyView(
            pagePaired(model)
                // THE ONE-TIME ASKS are sheets over this page, one at a time (Rust names at most
                // one), and only while no other sheet is up.
                .sheet(
                    isPresented: Binding(
                        get: { model.hasKeyPrompt && shell.sheet == nil },
                        set: { open in
                            if !open, model.hasKeyPrompt { send(event { $0.keyPromptAnswered = .init() }) }
                        }
                    )
                ) {
                    AskSheet(
                        icon: "Key",
                        title: model.keyPrompt.title,
                        message: model.keyPrompt.body,
                        accept: model.keyPrompt.saveLabel,
                        decline: model.keyPrompt.notNowLabel,
                        identifier: "backup-key-prompt",
                        onAccept: {
                            send(event { $0.keyPromptAnswered = .init() })
                            open(model.keyPrompt.save)
                        },
                        onDecline: { send(event { $0.keyPromptAnswered = .init() }) }
                    )
                }
                .sheet(
                    isPresented: Binding(
                        get: { model.hasNotifyAsk && shell.sheet == nil },
                        set: { open in
                            if !open, model.hasNotifyAsk { send(event { $0.notifyNotNow = .init() }) }
                        }
                    )
                ) {
                    AskSheet(
                        icon: "Bell",
                        title: model.notifyAsk.title,
                        message: model.notifyAsk.body,
                        accept: model.notifyAsk.allowLabel,
                        decline: model.notifyAsk.notNowLabel,
                        identifier: "backup-notify",
                        onAccept: { send(event { $0.notifyAllow = .init() }) },
                        onDecline: { send(event { $0.notifyNotNow = .init() }) }
                    )
                }
                // MOVING THE RECOVERY KEY ASKS FIRST (BackupKeyMove): Rust holds the ask; a swipe
                // away is Cancel.
                .sheet(
                    isPresented: Binding(
                        get: { model.hasKeyMove },
                        set: { open in
                            if !open { send(event { $0.keyMoveCancelled = .init() }) }
                        }
                    )
                ) {
                    ConfirmSheet(
                        model.keyMove,
                        onConfirm: { send(event { $0.keyMoveConfirmed = .init() }) },
                        onDismiss: { send(event { $0.keyMoveCancelled = .init() }) }
                    )
                }
                // USING THIS PHONE INSTEAD ASKS FIRST (BackupUsePhone, #1301): Cancel, a swipe away
                // and Back are the same answer, and only Continue confirms.
                .sheet(
                    isPresented: Binding(
                        get: { model.hasUsePhone },
                        set: { open in
                            if !open { send(BackupUsePhone.declined) }
                        }
                    )
                ) {
                    ConfirmSheet(
                        model.usePhone,
                        onConfirm: { send(BackupUsePhone.confirmed) },
                        onDismiss: { send(BackupUsePhone.declined) }
                    )
                }
        )
    }

    private func pagePaired(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                KitHeader(title: model.title)
                    .padding(.horizontal, -CentraidGeometry.pageMargin)
                if model.optionsPage {
                    options(model)
                } else {
                    overview(model)
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.top, 4)
            // THE FLOATING BAND STANDS OVER THE FOOT: the last rows scroll clear of it.
            .padding(.bottom, 120)
            .frame(maxWidth: .infinity, alignment: .leading)
            // THE READABLE COLUMN (ruling 27, #1202): Backup stood the iPad's whole width.
            .readableColumn(alignment: .leading)
        }
        // THE PAGE OPENS AT ITS TOP AND STAYS THERE as the read fills it in.
        .defaultScrollAnchor(.top)
        .hardTopScrollEdge()
        .background(Surface.page.ignoresSafeArea())
        .accessibilityIdentifier("backup-screen")
        .modifier(BackupPageBack(label: model.backLabel, onBack: onBack))
        .overlay(alignment: .bottom) {
            StatusLineView(status: model.status, identifier: "backup-status")
                .padding(.bottom, standsOnBand(model) ? BandMetrics.topGap + BandMetrics.height : 0)
        }
    }

    /// The Backup place's own page has the band over its foot; one pushed over another page has none.
    private func standsOnBand(_ model: Centraid_Core_V1_BackupHomeData) -> Bool {
        model.backLabel.isEmpty && !model.optionsPage && !model.hasDevice
    }

    // MARK: the pages

    @ViewBuilder
    private func overview(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        statusCard(model)
        asks(model)
        if model.hasSetup {
            group("") {
                Button { open(model.setup.open) } label: {
                    linkRow(tile: "Monitor", title: model.setup.title, detail: model.setup.detail)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("backup-setup")
            }
        }
        if !model.apps.isEmpty {
            group(model.appsHeading) { appRows(model.apps) }
        }
        if !model.destinations.isEmpty {
            group(model.devicesHeading) { devices(model) }
        }
        recovery(model)
        if model.hasOptions {
            group("") {
                Button { open(model.options) } label: {
                    linkRow(tile: "Settings", title: model.optionsLabel, detail: model.optionsDetail)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("backup-options")
            }
        }
    }

    /// BACKUP OPTIONS: the network rule, videos, how backup runs on this phone and where the key is kept.
    @ViewBuilder
    private func options(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.ruleChoices.isEmpty {
            group(model.travelHeading) { travel(model) }
            sentence(model.rulesFootnote)
                .padding(.top, 8)
                .padding(.horizontal, BackupEdge.text)
        }
        if !model.includeVideosLabel.isEmpty {
            group("") { includeVideos(model) }
        }
        ForEach([model.posture, model.backgroundNotice].filter { !$0.isEmpty }, id: \.self) { line in
            sentence(line)
                .padding(.top, 8)
                .padding(.horizontal, BackupEdge.text)
        }
        if !model.keyLine.isEmpty {
            group(model.storageHeading) {
                sentence(model.keyLine, id: "backup-key-line")
                    .padding(.horizontal, BackupEdge.text)
                    .padding(.vertical, 12)
                if !model.keySyncLabel.isEmpty {
                    hairline(BackupEdge.text)
                    Button {
                        send(event { $0.setKeySync = .with { $0.on = !model.keySynced } })
                    } label: {
                        Text(model.keySyncLabel)
                            .kitType(.row)
                            .foregroundStyle(AppAccent.shell.text)
                            .padding(.horizontal, BackupEdge.text)
                            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-key-sync")
                }
            }
        }
    }

    // MARK: the status card

    private func ground(_ tone: Centraid_Core_V1_BackupMarkTone) -> Color {
        switch tone {
        case .good: return StateColor.green.tint
        case .quiet: return Surface.fill
        case .working: return AppAccent.shell.tint ?? Surface.fill
        case .urgent: return StateColor.red.tint
        default: return StateColor.amber.tint
        }
    }

    private func tint(_ tone: Centraid_Core_V1_BackupMarkTone) -> Color {
        switch tone {
        case .good: return StateColor.green.text
        case .quiet: return Surface.meta
        case .working: return AppAccent.shell.text
        case .urgent: return StateColor.red.text
        default: return StateColor.amber.text
        }
    }

    private func cardAct(_ model: Centraid_Core_V1_BackupHomeData) -> (() -> Void)? {
        switch model.card.action {
        case .backUpNow: return { send(event { $0.backUpNow = .init() }) }
        case .pair, .pairAgain: return { open(model.addDestination) }
        case .usePhone: return { send(BackupUsePhone.pressed) }
        default: return nil
        }
    }

    /// WHERE THE BACKUP STANDS: a mark, a title, one sentence, the run's bar and at most one button.
    private func statusCard(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        let card = model.card
        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 12) {
                CentraidIconView(iconKey: card.mark, tint: tint(card.tone), size: 20 * markScale)
                    .frame(width: 40 * markScale, height: 40 * markScale)
                    .background(ground(card.tone), in: Circle())
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(card.title)
                        .kitType(.sheetTitle)
                        .foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    sentence(card.sentence, id: "backup-card-sentence")
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if card.running {
                if card.progressKnown {
                    KitProgressBar(fraction: Double(card.progressFraction), height: 6, fill: Surface.ink)
                        .accessibilityIdentifier("backup-progress")
                } else {
                    KitSpinner(label: "")
                }
            }
            if let act = cardAct(model) {
                KitInkButton(label: card.actionLabel, identifier: "backup-card-action", action: act)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .kitCard()
        .padding(.top, 4)
    }

    /// THE SENTENCE when backup alerts cannot arrive, in the attention tone on a card of its own under
    /// the status card, with Settings when Settings mends it (BackupNotifyOff).
    @ViewBuilder
    private func asks(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.notifyOff.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text(Self.unitsJoined(model.notifyOff))
                    .kitType(.meta)
                    .foregroundStyle(StateColor.amber.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("backup-notify-off")
                if !model.notifySettingsLabel.isEmpty {
                    KitOutlineButton(label: model.notifySettingsLabel) {
                        send(event { $0.notifyOpenSettings = .init() })
                    }
                    .accessibilityIdentifier("backup-notify-settings")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, BackupEdge.text)
            .padding(.vertical, 12)
            .kitCard()
            .padding(.top, 8)
        }
    }

    // MARK: groups

    /// ONE GROUP: its name in the small caps rung over one card of rows.
    @ViewBuilder
    private func group<Content: View>(_ heading: String, @ViewBuilder content: () -> Content) -> some View {
        if !heading.isEmpty {
            Text(heading)
                .kitType(.group)
                .foregroundStyle(Surface.meta)
                .padding(.leading, BackupEdge.text)
                .padding(.top, 20)
                .padding(.bottom, 6)
                .accessibilityAddTraits(.isHeader)
        } else {
            Spacer().frame(height: 20)
        }
        VStack(spacing: 0) { content() }
            .frame(maxWidth: .infinity, alignment: .leading)
            .kitCard()
            .clipShape(RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
    }

    /// A divider starts where its card's words do: after the tile, or at the edge once the tile is gone.
    private func hairline(_ start: CGFloat? = nil) -> some View {
        Rectangle().fill(Surface.line).frame(height: CentraidGeometry.hairline)
            .padding(.leading, start ?? (dynamicTypeSize < Theme.reflowSize ? BackupEdge.afterTile : BackupEdge.row))
    }

    /// A DEVICE ROW'S LINE: plain text, and at accessibility sizes one whose address stays whole.
    @ViewBuilder
    private func deviceText(_ text: String, rung: KitType, ink: Color) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            KitWholeTokens(text: Self.unitsJoined(text)).kitType(rung).foregroundStyle(ink)
        } else if rung == .row {
            Text(text).kitType(rung).foregroundStyle(ink)
        } else {
            Text(Self.unitsJoined(text))
                .kitType(.meta)
                .foregroundStyle(ink)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    /// WHAT A DEVICE HOLDS, THEN HOW IT STANDS, one line that wraps as one; the standing is amber when
    /// someone has to act on it (BackupMovedOn, BackupBehindFull).
    private func heldLine(_ row: Centraid_Core_V1_BackupDestinationRow, rung: KitType, ink: Color) -> some View {
        let held = Self.unitsJoined(row.held)
        let separator = held.isEmpty || row.standing.isEmpty ? "" : " \u{B7} "
        let standing = Text(row.standing).foregroundStyle(row.standingWarns ? StateColor.amber.text : ink)
        return (Text(held + separator).foregroundStyle(ink) + standing)
            .kitType(rung)
            .fixedSize(horizontal: false, vertical: true)
    }

    /// A NUMBER AND ITS UNIT STAY ON ONE LINE (#1202): "928 KB" broke as "928 / KB" at the largest text.
    /// Display only; the words are Rust's.
    private static func unitsJoined(_ text: String) -> String {
        text.replacingOccurrences(
            of: #"(\d) (bytes|KB|MB|GB|TB)\b"#,
            with: "$1\u{00A0}$2",
            options: .regularExpression
        )
    }

    /// One of the screen's sentences, drawn quietly.
    @ViewBuilder
    private func sentence(_ text: String, id: String? = nil) -> some View {
        let drawn = Text(Self.unitsJoined(text))
            .kitType(.meta)
            .foregroundStyle(Surface.meta)
            .fixedSize(horizontal: false, vertical: true)
        if let id { drawn.accessibilityIdentifier(id) } else { drawn }
    }

    /// "IN THIS BACKUP": one row per class (records, photo previews, photos and files), its mark,
    /// what it holds, what waits, and whether it is backed up. A row that waits draws its status in the amber state word.
    @ViewBuilder
    private func appRows(_ rows: [Centraid_Core_V1_BackupAppRow]) -> some View {
        ForEach(Array(rows.enumerated()), id: \.element.appID) { index, row in
            let copy = VStack(alignment: .leading, spacing: 1) {
                Text(row.name).kitType(.row).foregroundStyle(Surface.ink)
                if !row.detail.isEmpty { sentence(row.detail) }
                if !row.note.isEmpty { sentence(row.note) }
            }
            let mark = KitTile(iconKey: row.iconKey, size: 32)
            let status = Text(row.status)
                .kitType(.meta)
                .foregroundStyle(row.attention ? StateColor.amber.text : Surface.meta)
            let stacked = VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 12) {
                    if dynamicTypeSize < Theme.reflowSize { mark }
                    copy.frame(maxWidth: .infinity, alignment: .leading)
                }
                if !row.status.isEmpty {
                    status
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.leading, dynamicTypeSize < Theme.reflowSize ? 44 : 0)
                }
            }
            ViewThatFits(in: .horizontal) {
                if !dynamicTypeSize.isAccessibilitySize {
                    HStack(spacing: 12) {
                        mark
                        copy.frame(maxWidth: .infinity, alignment: .leading)
                        if !row.status.isEmpty {
                            status
                                .fixedSize(horizontal: true, vertical: false)
                                .multilineTextAlignment(.trailing)
                        }
                    }
                }
                stacked
            }
            .padding(.horizontal, BackupEdge.row)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibilityLabel.isEmpty ? row.name : row.accessibilityLabel)
            .accessibilityIdentifier("backup-class-\(row.appID)")
            if index < rows.count - 1 { hairline() }
        }
    }

    // MARK: devices

    @ViewBuilder
    private func devices(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        ForEach(Array(model.destinations.enumerated()), id: \.element.gatewayID) { index, row in
          let last = index == model.destinations.count - 1
          if row.hasOpen {
            deviceKey(row, last: last)
          } else {
            // THE ADDRESS WHOLE, AND ITS LINKS UNDER IT AT ACCESSIBILITY SIZES (#1202): beside
            // Forget the words were left a sliver, and "192.168.1.5" split mid-number.
            let stacked = dynamicTypeSize.isAccessibilitySize
            let layout = stacked
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
                : AnyLayout(HStackLayout(alignment: .center, spacing: 12))
            HStack(alignment: .top, spacing: 12) {
                KitTile(iconKey: "Monitor", size: 32)
                layout {
                    VStack(alignment: .leading, spacing: 1) {
                        deviceText(row.label, rung: .row, ink: Surface.ink)
                        if !row.held.isEmpty || !row.standing.isEmpty { heldLine(row, rung: .meta, ink: Surface.meta) }
                        if !row.backedUp.isEmpty { deviceText(row.backedUp, rung: .meta, ink: row.attention ? StateColor.amber.text : Surface.meta) }
                        if !row.detail.isEmpty { deviceText(row.detail, rung: .meta, ink: row.attention ? StateColor.amber.text : Surface.meta) }
                        ForEach(Array(row.notes.enumerated()), id: \.offset) { _, note in
                            deviceText(note, rung: .meta, ink: StateColor.amber.text)
                        }
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(row.accessibilityLabel.isEmpty ? row.label : row.accessibilityLabel)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    // UNDO, only while this phone has deletes held there (#1191).
                    if !row.undoLabel.isEmpty {
                        KitLink(label: row.undoLabel, dense: true, identifier: "backup-undo-\(row.gatewayID)") {
                            send(event { $0.undoHeld = .with { $0.gatewayID = row.gatewayID } })
                        }
                        .accessibilityLabel("\(row.undoLabel) \(row.label)")
                    }
                    // FORGET IS PLAIN AND VISIBLE, and needs no confirmation: it forgets this phone's
                    // pairing and nothing the backup device holds, and pairing again undoes it.
                    if !model.forgetLabel.isEmpty {
                        KitLink(label: model.forgetLabel, dense: true, identifier: "backup-forget-\(row.gatewayID)") {
                            send(event { $0.forgetDestination = .with { $0.gatewayID = row.gatewayID } })
                        }
                        .accessibilityLabel("\(model.forgetLabel) \(row.label)")
                    }
                }
            }
            .padding(.horizontal, BackupEdge.row)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
            if !last { hairline() }
          }
        }
    }

    /// A DEVICE ON THE LIST IS A KEY WITH A CHEVRON (BackupDevice): its name, what it holds and how it
    /// stands, and its notes in amber (BackupDeviceNotes, BackupHeld); its own page carries the rest,
    /// Undo and Forget included.
    private func deviceKey(_ row: Centraid_Core_V1_BackupDestinationRow, last: Bool) -> some View {
        VStack(spacing: 0) {
            Button { open(row.open) } label: {
                HStack(spacing: 12) {
                    KitTile(iconKey: "Monitor", size: 32)
                    VStack(alignment: .leading, spacing: 1) {
                        deviceText(row.label, rung: .row, ink: Surface.ink)
                        if !row.held.isEmpty || !row.standing.isEmpty { heldLine(row, rung: .meta, ink: Surface.meta) }
                        if !row.backedUp.isEmpty {
                            deviceText(row.backedUp, rung: .meta, ink: row.attention ? StateColor.amber.text : Surface.meta)
                        }
                        if !row.detail.isEmpty {
                            deviceText(row.detail, rung: .meta, ink: row.attention ? StateColor.amber.text : Surface.meta)
                        }
                        ForEach(Array(row.notes.enumerated()), id: \.offset) { _, note in
                            deviceText(note, rung: .meta, ink: StateColor.amber.text)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
                }
                .padding(.horizontal, BackupEdge.row)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(row.accessibilityLabel.isEmpty ? row.label : row.accessibilityLabel)
            .accessibilityIdentifier("backup-device-\(row.gatewayID)")
            if !last { hairline() }
        }
    }

    /// A DEVICE'S OWN PAGE: its row, then the one destructive action behind a confirm (BackupDevice).
    private func devicePage(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        let device = model.device
        let row = device.row
        return VStack(spacing: 0) {
            ScrollView {
                KitHeader(title: row.label)
                VStack(alignment: .leading, spacing: 16) {
                    VStack(alignment: .leading, spacing: 4) {
                        if !row.held.isEmpty || !row.standing.isEmpty { heldLine(row, rung: .row, ink: Surface.ink) }
                        if !row.backedUp.isEmpty { deviceText(row.backedUp, rung: .meta, ink: row.attention ? StateColor.amber.text : Surface.meta) }
                        if !row.detail.isEmpty { deviceText(row.detail, rung: .meta, ink: row.attention ? StateColor.amber.text : Surface.meta) }
                        ForEach(Array(row.notes.enumerated()), id: \.offset) { _, note in
                            deviceText(note, rung: .meta, ink: StateColor.amber.text)
                        }
                        if !row.undoLabel.isEmpty {
                            WordsTonalButton(label: row.undoLabel, identifier: "backup-undo-\(row.gatewayID)") {
                                send(event { $0.undoHeld = .with { $0.gatewayID = row.gatewayID } })
                            }
                            .padding(.top, 8)
                        }
                    }
                    .padding(.horizontal, BackupEdge.text)
                    .padding(.vertical, 14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .kitCard()
                    if !device.forgetLabel.isEmpty {
                        Button { confirmingForget = true } label: {
                            HStack(spacing: 10) {
                                if device.forgetting { ProgressView().tint(Surface.meta) }
                                Text(device.forgetLabel)
                                    .kitType(.row)
                                    .foregroundStyle(device.forgetting ? Surface.meta : StateColor.red.text)
                            }
                            .frame(maxWidth: .infinity, minHeight: 52)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(device.forgetting)
                        .kitCard()
                        .accessibilityIdentifier("backup-forget-\(row.gatewayID)")
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.bottom, 120)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Surface.page.ignoresSafeArea())
        .modifier(BackupPageBack(label: model.title, onBack: onBack))
        .overlay(alignment: .bottom) { StatusLineView(status: model.status, identifier: "backup-status") }
        .sheet(isPresented: $confirmingForget) {
            ConfirmSheet(
                device.forgetConfirm,
                onConfirm: {
                    confirmingForget = false
                    send(event { $0.forgetDestination = .with { $0.gatewayID = row.gatewayID } })
                },
                onDismiss: { confirmingForget = false }
            )
        }
    }

    // MARK: Wi-Fi and cellular

    /// THE THREE RULES, inline (BackupOptions): each its sentence at the card's one text edge, its mark
    /// at the other end, the picked one a filled check.
    @ViewBuilder
    private func travel(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        ForEach(Array(model.ruleChoices.enumerated()), id: \.element.stored) { index, choice in
            Button {
                // THE PASS SERVICE HEARS THE WRITE: the windows follow the rule.
                send(event { $0.ruleChosen = .with { $0.stored = choice.stored } })
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(choice.label)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                        sentence(choice.sentence)
                    }
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    RuleMark(picked: choice.picked)
                        .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 }
                }
                .padding(.horizontal, BackupEdge.text)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(KitRowPress())
            .accessibilityAddTraits(choice.picked ? [.isSelected] : [])
            .accessibilityIdentifier("backup-rule-\(choice.stored)")
            if index < model.ruleChoices.count - 1 { hairline(BackupEdge.text) }
        }
    }

    private func includeVideos(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        Toggle(isOn: Binding(
            get: { model.includeVideos },
            set: { value in send(event { $0.setIncludeVideos = .with { $0.include = value } }) }
        )) {
            VStack(alignment: .leading, spacing: 2) {
                Text(model.includeVideosLabel).kitType(.row).foregroundStyle(Surface.ink)
                if !model.includeVideosDetail.isEmpty { sentence(model.includeVideosDetail) }
            }
        }
        .kitToggle()
        .padding(.horizontal, BackupEdge.text)
        .frame(minHeight: 52)
        .accessibilityIdentifier("backup-include-videos")
    }

    // MARK: recovery

    /// ONE ROW: a tile, a name, an optional second line, and a chevron when it opens something.
    private func linkRow(
        tile: String,
        tileFill: Color? = nil,
        title: String,
        detail: String = "",
        detailWarns: Bool = false,
        chevron: Bool = true,
        detailID: String? = nil
    ) -> some View {
        HStack(spacing: 12) {
            if dynamicTypeSize < Theme.reflowSize { KitTile(iconKey: tile, size: 32, fill: tileFill) }
            VStack(alignment: .leading, spacing: 1) {
                Text(title).kitType(.row).foregroundStyle(Surface.ink)
                if !detail.isEmpty {
                    let line = Text(detail)
                        .kitType(.meta)
                        .foregroundStyle(detailWarns ? StateColor.amber.text : Surface.meta)
                    if let detailID { line.accessibilityIdentifier(detailID) } else { line }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if chevron, dynamicTypeSize < Theme.reflowSize {
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
            }
        }
        .padding(.horizontal, BackupEdge.row)
        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
        .contentShape(Rectangle())
    }

    /// "RECOVERY" at the page's end, one group as on Android: where the key is, its sentence and the
    /// keychain link, "Check my backup" with what it last found, and the way to restore.
    @ViewBuilder
    private func recovery(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.keyHeading.isEmpty || !model.checkLabel.isEmpty || !model.restoreLabel.isEmpty {
            group(model.recoveryHeading) {
                if !model.keyHeading.isEmpty {
                    let row = linkRow(
                        tile: "Key",
                        tileFill: StateColor.amber.fill,
                        title: model.keyHeading,
                        detail: model.keySummary,
                        detailWarns: model.keyWarning,
                        chevron: !model.keyShowLabel.isEmpty
                    )
                    if !model.keyShowLabel.isEmpty {
                        Button { open(model.keyShow) } label: { row }
                            .buttonStyle(.plain)
                            .accessibilityLabel("\(model.keyShowLabel). \(model.keySummary)")
                            .accessibilityIdentifier("backup-show-key")
                    } else {
                        row
                    }
                }
                if !model.checkLabel.isEmpty {
                    if !model.keyHeading.isEmpty { hairline() }
                    Button { open(model.check) } label: {
                        linkRow(
                            tile: "Check",
                            title: model.checkLabel,
                            detail: model.checkStatus,
                            detailWarns: model.checkWarning,
                            detailID: "backup-check-status"
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-check")
                }
                if !model.restoreLabel.isEmpty {
                    if !model.keyHeading.isEmpty || !model.checkLabel.isEmpty { hairline() }
                    restoreRow(model)
                }
            }
        }
    }

    /// RESTORE is Home's door; the row posts its press.
    private func restoreRow(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        Button { send(event { $0.restorePressed = .init() }) } label: {
            linkRow(tile: "History", title: model.restoreLabel)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("backup-restore")
    }
}

/// Where words start in a Backup card: at `text`, or `afterTile` in a card whose rows lead with a tile.
private enum BackupEdge {
    static let text: CGFloat = 16
    static let row: CGFloat = 12
    static let afterTile: CGFloat = row + 32 + 12
}

/// The way back to the page this one was opened from, named; nothing on the Backup place itself.
private struct BackupPageBack: ViewModifier {
    let label: String
    let onBack: () -> Void

    func body(content: Content) -> some View {
        if label.isEmpty {
            content
        } else {
            content
                .navigationBarBackButtonHidden(true)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        Button(action: onBack) {
                            HStack(spacing: 4) {
                                CentraidIconView(iconKey: "ChevronLeft", tint: Surface.ink, size: 16)
                                Text(label).kitType(.row).foregroundStyle(Surface.ink).lineLimit(1)
                            }
                            .headerKeyPlate(words: true)
                            .fixedSize()
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(KitWords.backTo(parent: label))
                        .accessibilityIdentifier("kit-pushed-back")
                    }
                    .withoutSharedGlass()
                }
        }
    }
}

/// THE RULE'S CHOICE MARK (BackupOptions): a hairline ring, and for the one picked an ink disc
/// with a white check.
private struct RuleMark: View {
    let picked: Bool

    var body: some View {
        ZStack {
            if picked {
                Circle().fill(Surface.ink)
                CentraidIconView(iconKey: "Check", tint: Surface.card, size: 12)
            } else {
                Circle().strokeBorder(Surface.meta, lineWidth: 1.5)
            }
        }
        .frame(width: 22, height: 22)
        .accessibilityHidden(true)
    }
}

/// THE ONE-TIME ASKS (RecoveryKeyPrompt, BackupNotifyAsk): a mark, the question, the one ink key and
/// "Not now" as a text key under it. A swipe away is "Not now".
private struct AskSheet: View {
    let icon: String
    let title: String
    let message: String
    let accept: String
    let decline: String
    let identifier: String
    let onAccept: () -> Void
    let onDecline: () -> Void

    var bodyView: some View {
        VStack(spacing: 8) {
            CentraidIconView(iconKey: icon, tint: StateColor.amber.text, size: 26)
                .frame(width: 52, height: 52)
                .background(StateColor.amber.tint, in: Circle())
                .accessibilityHidden(true)
            Text(title)
                .kitType(.section)
                .foregroundStyle(Surface.ink)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text(message)
                .kitType(.row)
                .foregroundStyle(Surface.body)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
        .accessibilityIdentifier("\(identifier)-ask")
    }

    var body: some View {
        SheetRoom(
            title: "",
            primary: SheetPrimary(
                label: accept,
                identifier: identifier == "backup-notify" ? "backup-notify-allow" : "\(identifier)-save",
                action: onAccept
            ),
            outlines: [SheetOutline(label: decline, link: true, ink: true, identifier: "\(identifier)-not-now", action: onDecline)],
            fit: true
        ) {
            bodyView
        }
    }
}
