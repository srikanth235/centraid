import SwiftUI

// THE BACKUP PAGE (`backup.home`; #1080, #1135, #1173), drawn as a Settings page: a status card, then
// grouped cards (In this backup, Backup devices, What travels when, Recovery). Home's half of the
// backup is the vault lockup's status line (`VaultHeader`).
//
// **THESE VIEWS DECIDE NOTHING** (R-1047-K1). Every sentence, the condition the status card draws
// (up to date, running, not reached, unpaired, moved), each row's words, the rule's short word and
// its three sentences, and what the last act did arrive in `BackupHomeState`. A view that needs one
// the state does not carry has a gap in the screen (`crates/screens/src/backup`), never a
// computation here. What is the view's is pushing the routes the state carries and the one local
// choice of whether the rule's sentences are open. The Android twin is `BackupScreens.kt`.

/// THE BACKUP PAGE.
struct BackupHomeView: View {
    let state: Centraid_Core_V1_BackupHomeState
    @ObservedObject var shell: ShellModel
    let send: (Centraid_Core_V1_BackupHomeEvent) -> Void
    /// Push a route the state carries: pairing another backup device (`add_destination`) and the
    /// recovery key (`key_show`).
    let open: (Centraid_Core_V1_Route) -> Void
    @State private var ruleOpen = false
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private func event(_ build: (inout Centraid_Core_V1_BackupHomeEvent) -> Void) -> Centraid_Core_V1_BackupHomeEvent {
        var event = Centraid_Core_V1_BackupHomeEvent()
        build(&event)
        return event
    }

    /// A COMMAND IS ONE UNBROKEN RUN: a non-breaking hyphen and spaces, so it never wraps at
    /// "centraid-" (display only; the words are Rust's).
    private static func unbroken(_ command: String) -> String {
        command.replacingOccurrences(of: "-", with: "\u{2011}").replacingOccurrences(of: " ", with: "\u{00A0}")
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

    /// ONE STEP'S WORDS, the command set in the terminal's face. At accessibility sizes the command
    /// is its own lines, one word to a line that shrinks to fit (#1202): inside the sentence the
    /// hyphen was the only place a line could break, and "centraid-" was left apart from "gateway".
    @ViewBuilder
    private func stepText(_ step: Centraid_Core_V1_BackupPairStep) -> some View {
        if dynamicTypeSize.isAccessibilitySize, !step.command.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text(step.before.trimmingCharacters(in: .whitespaces))
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                ForEach(Array(step.command.split(separator: " ").enumerated()), id: \.offset) { _, word in
                    Text(String(word))
                        .font(.system(.callout, design: .monospaced))
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.5)
                }
                if !step.after.trimmingCharacters(in: .whitespaces).isEmpty {
                    Text(step.after.trimmingCharacters(in: .whitespaces))
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                }
            }
        } else {
            (Text(step.before)
                + Text(Self.unbroken(step.command)).font(.system(.callout, design: .monospaced))
                + Text(step.after))
                .kitType(.row)
                .foregroundStyle(Surface.ink)
        }
    }

    /// BEFORE PAIRING (BackupUnpaired): one card, the two steps and the footnote, and nothing else. Every
    /// word is `model.unpaired`'s; the card's button is the page's pairing route.
    private func unpairedPage(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        let unpaired = model.unpaired
        return ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                KitHeader(title: model.title)
                    .padding(.horizontal, -CentraidGeometry.pageMargin)
                VStack(alignment: .leading, spacing: 10) {
                    CentraidIconView(iconKey: "Refresh", tint: StateColor.amber.text, size: 24)
                        .frame(width: 52, height: 52)
                        .background(StateColor.amber.text.opacity(0.14), in: Circle())
                        .accessibilityHidden(true)
                    Text(unpaired.title)
                        .kitType(.section)
                        .foregroundStyle(Surface.ink)
                        .accessibilityAddTraits(.isHeader)
                    sentence(unpaired.body)
                    KitInkButton(label: unpaired.actionLabel, identifier: "backup-add-destination") {
                        open(model.addDestination)
                    }
                    .padding(.top, 6)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(16)
                .kitCard()
                .padding(.top, 8)
                group(unpaired.stepsHeading) {
                    ForEach(Array(unpaired.steps.enumerated()), id: \.offset) { index, step in
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text("\(index + 1)")
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                                .frame(width: 22)
                            stepText(step)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 12)
                        if index < unpaired.steps.count - 1 { Divider().padding(.leading, 46) }
                    }
                }
                sentence(unpaired.foot)
                    .padding(.top, 14)
                    .padding(.horizontal, 4)
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.top, 4)
            .padding(.bottom, 32)
            .frame(maxWidth: .infinity, alignment: .leading)
            // THE READABLE COLUMN (ruling 27, #1202): Backup stood the iPad's whole width.
            .readableColumn(alignment: .leading)
        }
        // THE ROWS STOP AT THE BAR'S EDGE (#1202, S2-5): without it they scroll under the clock and
        // the status icons with nothing between. The Android page is laid out inside the safe area.
        .hardTopScrollEdge()
        .background(Surface.page.ignoresSafeArea())
        .accessibilityIdentifier("backup-screen")
    }

    private func page(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if model.hasUnpaired { return AnyView(unpairedPage(model)) }
        return AnyView(
            pagePaired(model)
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
        )
    }

    private func pagePaired(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    KitHeader(title: model.title)
                        .padding(.horizontal, -CentraidGeometry.pageMargin)
                    statusCard(model)
                    if !model.apps.isEmpty {
                        group(model.appsHeading) { appRows(model.apps) }
                    }
                    if !model.appsWaiting.isEmpty {
                        group(model.waitingHeading) { appRows(model.appsWaiting) }
                    }
                    if !model.destinations.isEmpty {
                        group(model.devicesHeading) { devices(model) }
                    } else if !model.addDestinationLabel.isEmpty {
                        group("") { addDevice(model) }
                    }
                    if !model.ruleChoices.isEmpty {
                        group(model.travelHeading) { travel(model) }
                    }
                    recovery(model)
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 4)
                // THE FLOATING BAND STANDS OVER THE FOOT: the last rows scroll clear of it.
                .padding(.bottom, 120)
                .frame(maxWidth: .infinity, alignment: .leading)
                // THE READABLE COLUMN (ruling 27, #1202): Backup stood the iPad's whole width.
                .readableColumn(alignment: .leading)
                .id(Self.top)
            }
            // THE PAGE OPENS AT ITS TOP AND STAYS THERE as the read fills it in.
            .defaultScrollAnchor(.top)
            .onAppear { proxy.scrollTo(Self.top, anchor: .top) }
            .onChange(of: shell.backupScrollTop) { _, _ in
                kitWithAnimation { proxy.scrollTo(Self.top, anchor: .top) }
            }
        }
        .hardTopScrollEdge()
        .background(Surface.page.ignoresSafeArea())
        .accessibilityIdentifier("backup-screen")
        // A DEVICE FORGOTTEN OR ADDED CHANGES THE PINS: the mover must never trust a certificate this
        // phone no longer pairs with.
        .onChange(of: model.destinations.map(\.gatewayID)) { _, _ in shell.refreshUploadPins() }
    }

    private static let top = "backup-top"

    // MARK: the status card

    private func markKey(_ model: Centraid_Core_V1_BackupHomeData) -> String {
        switch model.condition {
        case .upToDate: return "Check"
        case .running, .catchingUp: return "Refresh"
        default: return "AlertCircle"
        }
    }

    private func tint(_ model: Centraid_Core_V1_BackupHomeData) -> Color {
        switch model.condition {
        case .upToDate: return StateColor.green.text
        case .running, .catchingUp: return Surface.meta
        case .notReached, .attention: return StateColor.amber.text
        default: return model.line.tone == .urgent ? StateColor.red.text : StateColor.amber.text
        }
    }

    /// WHERE THE BACKUP STANDS, and the one act that moves it: "Back up now", or with nothing paired
    /// "Add backup device".
    private func statusCard(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                // THE STATE'S MARK (Backup, BackupRunning, BackupFailed): a round badge in the state's
                // pale ground, its glyph in the state's colour.
                CentraidIconView(iconKey: markKey(model), tint: tint(model), size: 20)
                    .frame(width: 40, height: 40)
                    .background(tint(model).opacity(0.14), in: Circle())
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(model.line.sentence)
                        .kitType(.section)
                        .foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                    if !model.line.detail.isEmpty { sentence(model.line.detail) }
                    if !model.lastGood.isEmpty { sentence(model.lastGood, id: "backup-last-good") }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            // THE ONE-TIME PROMPT after the first confirmed backup (#1188, NB5): dismissible, no checkbox.
            if model.hasKeyPrompt {
                VStack(alignment: .leading, spacing: 8) {
                    Text(model.keyPrompt.title).kitType(.section).foregroundStyle(Surface.ink)
                    sentence(model.keyPrompt.body)
                    HStack(spacing: 16) {
                        Button {
                            send(event { $0.keyPromptAnswered = .init() })
                            open(model.keyPrompt.save)
                        } label: {
                            Text(model.keyPrompt.saveLabel).kitType(.row).foregroundStyle(AppAccent.shell.text)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("backup-key-prompt-save")
                        Button {
                            send(event { $0.keyPromptAnswered = .init() })
                        } label: {
                            Text(model.keyPrompt.notNowLabel).kitType(.row).foregroundStyle(Surface.meta)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("backup-key-prompt-not-now")
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("backup-key-prompt")
            }
            // THE ASK FOR NOTIFICATIONS after the first device is paired (#1188, NB2): the explanation first,
            // the system prompt only after "Allow notifications".
            if model.hasNotifyAsk {
                VStack(alignment: .leading, spacing: 8) {
                    Text(model.notifyAsk.title).kitType(.section).foregroundStyle(Surface.ink)
                    sentence(model.notifyAsk.body)
                    HStack(spacing: 16) {
                        Button {
                            send(event { $0.notifyAllow = .init() })
                        } label: {
                            Text(model.notifyAsk.allowLabel).kitType(.row).foregroundStyle(AppAccent.shell.text)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("backup-notify-allow")
                        Button {
                            send(event { $0.notifyNotNow = .init() })
                        } label: {
                            Text(model.notifyAsk.notNowLabel).kitType(.row).foregroundStyle(Surface.meta)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("backup-notify-not-now")
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("backup-notify-ask")
            }
            // WHEN BACKUP ALERTS CANNOT ARRIVE, the phone's sentence, with Settings when Settings mends it.
            if !model.notifyOff.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    sentence(model.notifyOff, id: "backup-notify-off")
                    if !model.notifySettingsLabel.isEmpty {
                        Button {
                            send(event { $0.notifyOpenSettings = .init() })
                        } label: {
                            Text(model.notifySettingsLabel).kitType(.row).foregroundStyle(AppAccent.shell.text)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("backup-notify-settings")
                    }
                }
            }
            // WHY THE DEVICE IS NOT ANSWERING is an amber callout of its own, not a quiet line: the
            // same kit callout on both platforms (`WordsCallout`), the sentence beside its mark.
            if !model.reason.isEmpty {
                WordsCallout(text: model.reason, state: .amber, identifier: "backup-reason")
            }
            if !model.progress.isEmpty {
                if model.progressKnown {
                    // THE RUN'S BAR (BackupRunning): what a gateway has acknowledged of the whole,
                    // and the bytes still to go under it.
                    VStack(alignment: .leading, spacing: 8) {
                        KitProgressBar(fraction: Double(model.progressFraction), height: 6, fill: AppAccent.shell.text)
                        Text(model.progress)
                            .kitType(.meta)
                            .fontWeight(.semibold)
                            .foregroundStyle(AppAccent.shell.text)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.top, 6)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("backup-progress")
                } else {
                    KitSpinner(label: model.progress).accessibilityIdentifier("backup-progress")
                }
            }
            ForEach(model.line.waiting.map(\.sentence).filter { !$0.isEmpty }, id: \.self) { reason in
                sentence(reason)
            }
            if !model.backgroundNotice.isEmpty {
                sentence(model.backgroundNotice, id: "backup-background-notice")
            }
            if !model.notice.isEmpty { sentence(model.notice, id: "backup-notice") }
            if !model.backUpNowLabel.isEmpty {
                if model.ink == .backUpNow {
                    KitInkButton(label: model.backUpNowLabel) { send(event { $0.backUpNow = .init() }) }
                        .disabled(!model.backUpNowEnabled)
                        .accessibilityIdentifier("backup-now")
                } else {
                    KitOutlineButton(label: model.backUpNowLabel) { send(event { $0.backUpNow = .init() }) }
                        .disabled(!model.backUpNowEnabled)
                        .accessibilityIdentifier("backup-now")
                }
            } else if model.destinations.isEmpty, !model.addDestinationLabel.isEmpty {
                KitInkButton(label: model.addDestinationLabel) { open(model.addDestination) }
                    .accessibilityIdentifier("backup-add-destination")
            }
            // A DEVICE THAT NO LONGER KNOWS THIS PHONE (ruling 28): the card that says "Pair it again" carries
            // the way back, the same pairing page as the row below.
            if !model.pairAgainLabel.isEmpty {
                KitInkButton(label: model.pairAgainLabel) { open(model.pairAgain) }
                    .accessibilityIdentifier("backup-card-pair-again")
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .kitCard()
        .padding(.top, 4)
    }

    // MARK: groups

    /// ONE GROUP: its name in the small caps rung over one card of rows.
    @ViewBuilder
    private func group<Content: View>(_ heading: String, @ViewBuilder content: () -> Content) -> some View {
        if !heading.isEmpty {
            Text(heading)
                .kitType(.group)
                .foregroundStyle(Surface.meta)
                .padding(.leading, 4)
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

    private func hairline() -> some View {
        Rectangle().fill(Surface.line).frame(height: CentraidGeometry.hairline).padding(.leading, 56)
    }

    /// A DEVICE ROW'S LINE: plain text, and at accessibility sizes one whose address stays whole.
    @ViewBuilder
    private func deviceText(_ text: String, rung: KitType, ink: Color) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            KitWholeTokens(text: Self.unitsJoined(text)).kitType(rung).foregroundStyle(ink)
        } else if rung == .row {
            Text(text).kitType(rung).foregroundStyle(ink)
        } else {
            sentence(text)
        }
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
                .foregroundStyle(row.waiting ? StateColor.amber.text : Surface.meta)
            let stacked = VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 12) {
                    mark
                    copy.frame(maxWidth: .infinity, alignment: .leading)
                }
                if !row.status.isEmpty {
                    status
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.leading, 44)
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
            .padding(.horizontal, 12)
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
        ForEach(model.destinations, id: \.gatewayID) { row in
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
                        if !row.held.isEmpty { deviceText(row.held, rung: .meta, ink: Surface.meta) }
                        if !row.backedUp.isEmpty { deviceText(row.backedUp, rung: .meta, ink: Surface.meta) }
                        if !row.detail.isEmpty { deviceText(row.detail, rung: .meta, ink: Surface.meta) }
                        ForEach(Array(row.notes.enumerated()), id: \.offset) { _, note in
                            deviceText(note, rung: .meta, ink: Surface.meta)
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
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
            hairline()
        }
        if !model.addDestinationLabel.isEmpty { addDevice(model) }
    }

    private func addDevice(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        Button { open(model.addDestination) } label: {
            HStack(spacing: 12) {
                CentraidIconView(iconKey: "Plus", tint: AppAccent("").text, size: 18).frame(width: 32)
                Text(model.addDestinationLabel).kitType(.row).foregroundStyle(AppAccent("").text)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("backup-add-destination")
    }

    // MARK: what travels when

    @ViewBuilder
    private func travel(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        // "Back up over": the picked rule's short word, opening the three sentences it can be.
        Button { kitWithAnimation { ruleOpen.toggle() } } label: {
            HStack(spacing: 8) {
                Text(model.overLabel).kitType(.row).foregroundStyle(Surface.ink)
                Spacer(minLength: 8)
                Text(model.overValue).kitType(.row).foregroundStyle(Surface.meta)
                CentraidIconView(iconKey: ruleOpen ? "ChevronDown" : "ChevronRight", tint: Surface.meta, size: 16)
            }
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(model.overLabel), \(model.overValue)")
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("backup-over")
        if ruleOpen {
            ForEach(model.ruleChoices, id: \.stored) { choice in
                Button {
                    // THE PASS SERVICE HEARS THE WRITE: the windows follow the rule.
                    send(event { $0.ruleChosen = .with { $0.stored = choice.stored } })
                } label: {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        RuleMark(picked: choice.picked)
                            .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 }
                        Text(choice.sentence)
                            .kitType(.meta)
                            .foregroundStyle(choice.picked ? Surface.ink : Surface.meta)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(KitRowPress())
                .accessibilityAddTraits(choice.picked ? [.isSelected] : [])
                .accessibilityIdentifier("backup-rule-\(choice.stored)")
            }
        }
        if !model.posture.isEmpty {
            sentence(model.posture, id: "backup-posture")
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        if !model.includeVideosLabel.isEmpty {
            Rectangle().fill(Surface.line).frame(height: CentraidGeometry.hairline).padding(.leading, 16)
            Toggle(isOn: Binding(
                get: { model.includeVideos },
                set: { value in send(event { $0.setIncludeVideos = .with { $0.include = value } }) }
            )) {
                Text(model.includeVideosLabel).kitType(.row).foregroundStyle(Surface.ink)
            }
            .kitToggle()
            .padding(.horizontal, 16)
            .frame(minHeight: 52)
            .accessibilityIdentifier("backup-include-videos")
        }
    }

    // MARK: recovery

    /// WHERE THE RECOVERY KEY IS, and what can be done about it. A warning carries the amber word;
    /// the key row opens the words behind the passcode. Restore is Home's door.
    @ViewBuilder
    private func recovery(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.keyHeading.isEmpty || !model.restoreLabel.isEmpty || !model.checkLabel.isEmpty {
            group(model.keyHeading) {
                if !model.keyHeading.isEmpty {
                    let row = HStack(spacing: 12) {
                        KitTile(iconKey: "Key", size: 32)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(model.keyHeading).kitType(.row).foregroundStyle(Surface.ink)
                            Text(model.keySummary)
                                .kitType(.meta)
                                .foregroundStyle(model.keyWarning ? StateColor.amber.text : Surface.meta)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        if !model.keyShowLabel.isEmpty {
                            CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
                        }
                    }
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                    .contentShape(Rectangle())
                    if !model.keyShowLabel.isEmpty {
                        Button { open(model.keyShow) } label: { row }
                            .buttonStyle(.plain)
                            .accessibilityLabel("\(model.keyShowLabel). \(model.keySummary)")
                            .accessibilityIdentifier("backup-show-key")
                    } else {
                        row
                    }
                    hairline()
                    sentence(model.keyLine, id: "backup-key-line")
                        .padding(.horizontal, 16)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !model.keySyncLabel.isEmpty {
                        hairline()
                        KitLink(label: model.keySyncLabel, identifier: "backup-key-sync") {
                            send(event { $0.setKeySync = .with { $0.on = !model.keySynced } })
                        }
                        .padding(.horizontal, 16)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    }
                }
                if !model.checkLabel.isEmpty {
                    if !model.keyHeading.isEmpty { hairline() }
                    Button { open(model.check) } label: {
                        HStack(spacing: 12) {
                            KitTile(iconKey: "Check", size: 32)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(model.checkLabel).kitType(.row).foregroundStyle(Surface.ink)
                                if !model.checkStatus.isEmpty {
                                    Text(model.checkStatus)
                                        .kitType(.meta)
                                        .foregroundStyle(model.checkWarning ? StateColor.amber.text : Surface.meta)
                                        .accessibilityIdentifier("backup-check-status")
                                }
                                if !model.checkRate.isEmpty {
                                    Text(model.checkRate)
                                        .kitType(.meta)
                                        .foregroundStyle(Surface.meta)
                                        .accessibilityIdentifier("backup-check-rate")
                                }
                            }
                            Spacer(minLength: 0)
                            CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
                        }
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-check")
                }
                if !model.restoreLabel.isEmpty {
                    if !model.keyHeading.isEmpty || !model.checkLabel.isEmpty { hairline() }
                    Button { send(event { $0.restorePressed = .init() }) } label: {
                        HStack(spacing: 12) {
                            KitTile(iconKey: "History", size: 32)
                            Text(model.restoreLabel).kitType(.row).foregroundStyle(Surface.ink)
                            Spacer(minLength: 0)
                            CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
                        }
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-restore")
                }
            }
        }
    }
}

/// THE RULE'S CHOICE MARK: a hairline ring, and a filled centre for the one picked.
private struct RuleMark: View {
    let picked: Bool

    var body: some View {
        ZStack {
            Circle()
                .strokeBorder(picked ? Surface.ink : Surface.border, lineWidth: 1.5)
            if picked {
                Circle().fill(Surface.ink).padding(5)
            }
        }
        .frame(width: 20, height: 20)
        .accessibilityHidden(true)
    }
}
