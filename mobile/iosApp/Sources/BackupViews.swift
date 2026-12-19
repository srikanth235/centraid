import SwiftUI

// THE BACKUP PAGE (`backup.home`; #1080, #1135, #1173), drawn as a Settings page: a status card, then
// grouped cards (In this backup, Backup devices, Recovery, Wi-Fi and cellular, Recovery key). Home's half of the
// backup is the vault lockup's status line (`VaultHeader`).
//
// **THESE VIEWS DECIDE NOTHING** (R-1047-K1). Every sentence, the condition the status card draws
// (up to date, running, not reached, unpaired, moved), each row's words, the rule's short word and
// its three sentences, and what the last act did arrive in `BackupHomeState`. A view that needs one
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
    @Environment(\.colorScheme) private var scheme
    @ScaledMetric(relativeTo: .title3) private var markScale: CGFloat = 1
    @State private var confirmingForget = false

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
            let after = step.after.trimmingCharacters(in: .whitespaces)
            let closes = after.allSatisfy { $0.isPunctuation }
            let words = step.command.split(separator: " ").map(String.init)
            VStack(alignment: .leading, spacing: 4) {
                Text(step.before.trimmingCharacters(in: .whitespaces))
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                ForEach(Array(words.enumerated()), id: \.offset) { index, word in
                    Text(Self.unbroken(word) + (closes && index == words.count - 1 ? after : ""))
                        .font(.system(.callout, design: .monospaced))
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1)
                        .kitHeld()
                }
                if !after.isEmpty, !closes {
                    Text(after)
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
                VStack(alignment: .center, spacing: 8) {
                    CentraidIconView(iconKey: "Refresh", tint: StateColor.amber.text, size: 26)
                        .frame(width: 52, height: 52)
                        .background(StateColor.amber.tint, in: Circle())
                        .accessibilityHidden(true)
                    Text(unpaired.title)
                        .kitType(.section)
                        .fixedSize(horizontal: false, vertical: true)
                        .foregroundStyle(Surface.ink)
                        .multilineTextAlignment(.center)
                        .accessibilityAddTraits(.isHeader)
                    sentence(unpaired.body)
                        .multilineTextAlignment(.center)
                    KitInkButton(label: unpaired.actionLabel, identifier: "backup-add-destination") {
                        open(model.addDestination)
                    }
                    .padding(.top, 6)
                }
                .frame(maxWidth: .infinity)
                .padding(16)
                .kitCard()
                .padding(.top, 8)
                group(unpaired.stepsHeading) {
                    ForEach(Array(unpaired.steps.enumerated()), id: \.offset) { index, step in
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text("\(index + 1)")
                                .kitType(.meta)
                                .kitStrong()
                                .foregroundStyle(Surface.ink)
                                .kitScaledSquare(24, relativeTo: .footnote)
                                .background(Surface.line, in: Circle())
                                .accessibilityHidden(true)
                            stepText(step)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 12)
                        if index < unpaired.steps.count - 1 { Divider().padding(.leading, 48) }
                    }
                }
                sentence(unpaired.foot)
                    .padding(.top, 14)
                    .padding(.horizontal, 4)
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.top, 4)
            // THE FLOATING BAND STANDS OVER THE FOOT (BackupUnpaired): the footnote scrolls clear of it.
            .padding(.bottom, 120)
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
        if model.close { return AnyView(Color.clear.onAppear { onBack() }) }
        if model.hasDevice { return AnyView(devicePage(model)) }
        if model.hasUnpaired { return AnyView(unpairedPage(model)) }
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
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    KitHeader(title: model.title)
                        .padding(.horizontal, -CentraidGeometry.pageMargin)
                    statusCard(model)
                    if !model.apps.isEmpty {
                        group(model.appsHeading) { appRows(model.apps) }
                    }
                    if !model.destinations.isEmpty {
                        group(model.devicesHeading) { devices(model) }
                    } else if !model.addDestinationLabel.isEmpty {
                        group("") { addDevice(model) }
                    }
                    recovery(model)
                    if !model.ruleChoices.isEmpty {
                        group(model.travelHeading) { travel(model) }
                    }
                    if !model.includeVideosLabel.isEmpty {
                        group("") { includeVideos(model) }
                    }
                    // HOW BACKUP RUNS ON THIS PHONE sits with the rules it qualifies, not in the card
                    // (BA-2): the card says only where the backup stands.
                    if !model.posture.isEmpty {
                        sentence(model.posture, id: "backup-posture")
                            .padding(.top, 8)
                            .padding(.horizontal, 16)
                    }
                    if !model.backgroundNotice.isEmpty {
                        sentence(model.backgroundNotice, id: "backup-background-notice")
                            .padding(.top, 6)
                            .padding(.horizontal, 16)
                    }
                    if !model.backUpNowLabel.isEmpty {
                        // THE ONE INK KEY when Rust names it the page's act, tonal beside another
                        // (a key warning's "Show recovery key").
                        Group {
                            if model.ink == .backUpNow {
                                KitInkButton(label: model.backUpNowLabel) { send(event { $0.backUpNow = .init() }) }
                                    .accessibilityIdentifier("backup-now")
                            } else {
                                WordsTonalButton(label: model.backUpNowLabel, identifier: "backup-now") {
                                    send(event { $0.backUpNow = .init() })
                                }
                            }
                        }
                        .disabled(!model.backUpNowEnabled)
                        .padding(.top, 16)
                    }
                    recoveryKey(model)
                    if !model.restoreLabel.isEmpty {
                        group("") { restoreRow(model) }
                    }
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
    }

    private static let top = "backup-top"

    // MARK: the status card

    private func ground(_ model: Centraid_Core_V1_BackupHomeData) -> Color {
        switch model.condition {
        case .upToDate: return StateColor.green.tint
        case .running, .catchingUp: return Surface.fill
        case .notReached, .attention: return StateColor.amber.tint
        default: return model.line.tone == .urgent ? StateColor.red.tint : StateColor.amber.tint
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

    /// THE CARD'S ONE ACT, a compact pill in the shell's wash (BackupBehind, BackupPairAgain): only
    /// when the backup needs the member, which Rust says (`cardBackUpNow`). A healthy or running card
    /// carries none; "Back up now" also stands at the page's end.
    private func cardAct(_ model: Centraid_Core_V1_BackupHomeData) -> (label: String, id: String, run: () -> Void)? {
        if !model.pairAgainLabel.isEmpty {
            return (model.pairAgainLabel, "backup-card-pair-again", { open(model.pairAgain) })
        }
        if model.destinations.isEmpty, !model.addDestinationLabel.isEmpty {
            return (model.addDestinationLabel, "backup-card-add-destination", { open(model.addDestination) })
        }
        guard model.cardBackUpNow else { return nil }
        return (model.backUpNowLabel, "backup-card-now", { send(event { $0.backUpNow = .init() }) })
    }

    /// WHERE THE BACKUP STANDS (BackupChecked, BackupBehind): a centred card, its mark, the headline,
    /// then what it holds. While a pass runs (BackupRunning) the card is a row over the run's bar.
    private func statusCard(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        let running = model.condition == .running && !model.progress.isEmpty
        let compact = model.condition == .upToDate && !dynamicTypeSize.isAccessibilitySize
        let inRow = running || compact
        return VStack(alignment: inRow ? .leading : .center, spacing: 8) {
            if inRow {
                HStack(alignment: .center, spacing: compact ? 16 : 10) {
                    mark(model, size: compact ? 40 : 36)
                    VStack(alignment: .leading, spacing: 2) { headline(model, centred: false) }
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                if running { progress(model) }
            } else {
                mark(model, size: 52)
                VStack(alignment: .center, spacing: 2) { headline(model, centred: true) }
                    .frame(maxWidth: .infinity)
            }
            // WHY THE DEVICE IS NOT ANSWERING is an amber callout of its own, not a quiet line.
            if !model.reason.isEmpty {
                WordsCallout(text: model.reason, state: .amber, identifier: "backup-reason")
                    .padding(.top, 4)
            }
            if !running {
                ForEach(model.line.waiting.map(\.sentence).filter { !$0.isEmpty }, id: \.self) { reason in
                    sentence(reason).multilineTextAlignment(.center)
                }
            }
            asks(model)
            if !model.notice.isEmpty {
                sentence(model.notice, id: "backup-notice")
                    .multilineTextAlignment(inRow ? .leading : .center)
            }
            if let act = cardAct(model) {
                Button(action: act.run) {
                    Text(act.label)
                        .kitType(.action)
                        .foregroundStyle(AppAccent.shell.text)
                        .padding(.horizontal, 18)
                        .frame(minHeight: 40)
                        .background(AppAccent.shell.wash(dark: scheme == .dark), in: Capsule())
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .accessibilityIdentifier(act.id)
            }
            // THE WAY BACK ON A VAULT ANOTHER PHONE TOOK (BackupMovedOn, #1301): an outlined verb.
            if !model.usePhoneLabel.isEmpty {
                KitOutlineButton(label: model.usePhoneLabel) { send(BackupUsePhone.pressed) }
                    .environment(\.inChoiceStack, true)
                    .accessibilityIdentifier("backup-use-phone")
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: inRow ? .leading : .center)
        .kitCard()
        .padding(.top, 4)
    }

    /// THE STATE'S MARK: a round badge in the state's pale ground, its glyph in the state's colour.
    private func mark(_ model: Centraid_Core_V1_BackupHomeData, size: CGFloat) -> some View {
        CentraidIconView(iconKey: model.mark, tint: tint(model), size: size * markScale / 2)
            .frame(width: size * markScale, height: size * markScale)
            .background(ground(model), in: Circle())
            .accessibilityHidden(true)
    }

    /// THE HEADLINE FIRST, then the bytes, then what the others hold.
    @ViewBuilder
    private func headline(_ model: Centraid_Core_V1_BackupHomeData, centred: Bool) -> some View {
        Text(model.line.sentence)
            .kitType(.section)
            .foregroundStyle(Surface.ink)
            .multilineTextAlignment(centred ? .center : .leading)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityAddTraits(.isHeader)
        if !model.line.detail.isEmpty {
            sentence(model.line.detail).multilineTextAlignment(centred ? .center : .leading)
        }
        if !model.lastGood.isEmpty {
            sentence(model.lastGood, id: "backup-last-good").multilineTextAlignment(centred ? .center : .leading)
        }
    }

    /// THE RUN'S BAR (BackupRunning): what a gateway has acknowledged of the whole, the bytes to go
    /// on its left and what waits on its right.
    @ViewBuilder
    private func progress(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        let waiting = model.line.waiting.map(\.sentence).filter { !$0.isEmpty }
        VStack(alignment: .leading, spacing: 8) {
            if model.progressKnown {
                KitProgressBar(fraction: Double(model.progressFraction), height: 6, fill: Surface.ink)
            } else {
                KitSpinner(label: "")
            }
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(model.progress).kitType(.meta).kitStrong().foregroundStyle(Surface.ink)
                    Spacer(minLength: 8)
                    ForEach(waiting, id: \.self) { sentence($0) }
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(model.progress).kitType(.meta).kitStrong().foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                    ForEach(waiting, id: \.self) { sentence($0) }
                }
            }
        }
        .padding(.top, 6)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("backup-progress")
    }

    /// THE SENTENCE when backup alerts cannot arrive, with Settings when Settings mends it. The
    /// recovery key prompt and the notifications ask are sheets over the page (`askSheets`).
    @ViewBuilder
    private func asks(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.notifyOff.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                sentence(model.notifyOff, id: "backup-notify-off")
                if !model.notifySettingsLabel.isEmpty {
                    Button {
                        send(event { $0.notifyOpenSettings = .init() })
                    } label: {
                        Text(model.notifySettingsLabel).kitType(.row).foregroundStyle(AppAccent.shell.text)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-notify-settings")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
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
                .foregroundStyle(row.waiting ? StateColor.amber.text : Surface.meta)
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
        let addRow = !model.addDestinationLabel.isEmpty
        ForEach(Array(model.destinations.enumerated()), id: \.element.gatewayID) { index, row in
          let last = index == model.destinations.count - 1 && !addRow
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
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
            if !last { hairline() }
          }
        }
        if addRow { addDevice(model) }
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
                .padding(.horizontal, 12)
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
                    .padding(14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .kitCard()
                    if !device.forgetLabel.isEmpty {
                        Button { confirmingForget = true } label: {
                            Text(device.forgetLabel)
                                .kitType(.row)
                                .foregroundStyle(StateColor.red.text)
                                .frame(maxWidth: .infinity, minHeight: 52)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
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
        .navigationBarBackButtonHidden(true)
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button(action: onBack) {
                    HStack(spacing: 4) {
                        CentraidIconView(iconKey: "ChevronLeft", tint: Surface.ink, size: 16)
                        Text(model.title).kitType(.row).foregroundStyle(Surface.ink).lineLimit(1)
                    }
                    .headerKeyPlate(words: true)
                    .fixedSize()
                }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.backTo(parent: model.title))
                .accessibilityIdentifier("kit-pushed-back")
            }
            .withoutSharedGlass()
        }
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

    // MARK: Wi-Fi and cellular

    /// THE THREE RULES, inline (BackupSettingsEnd): each its sentence beside a mark, the picked one
    /// a filled check.
    @ViewBuilder
    private func travel(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        ForEach(Array(model.ruleChoices.enumerated()), id: \.element.stored) { index, choice in
            Button {
                // THE PASS SERVICE HEARS THE WRITE: the windows follow the rule.
                send(event { $0.ruleChosen = .with { $0.stored = choice.stored } })
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    RuleMark(picked: choice.picked)
                        .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 }
                    Text(choice.sentence)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(KitRowPress())
            .accessibilityAddTraits(choice.picked ? [.isSelected] : [])
            .accessibilityIdentifier("backup-rule-\(choice.stored)")
            if index < model.ruleChoices.count - 1 { hairline() }
        }
    }

    private func includeVideos(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        Toggle(isOn: Binding(
            get: { model.includeVideos },
            set: { value in send(event { $0.setIncludeVideos = .with { $0.include = value } }) }
        )) {
            Text(model.includeVideosLabel).kitType(.row).foregroundStyle(Surface.ink)
        }
        .kitToggle()
        .padding(.horizontal, 12)
        .frame(minHeight: 52)
        .accessibilityIdentifier("backup-include-videos")
    }

    // MARK: recovery

    /// ONE ROW: a tile, a name, an optional second line, and a chevron when it opens something.
    private func linkRow(
        tile: String,
        title: String,
        detail: String = "",
        detailWarns: Bool = false,
        chevron: Bool = true,
        detailID: String? = nil
    ) -> some View {
        HStack(spacing: 12) {
            if dynamicTypeSize < Theme.reflowSize { KitTile(iconKey: tile, size: 32) }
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
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
        .contentShape(Rectangle())
    }

    /// "RECOVERY" under the devices (BackupChecked): where the key is, and "Check my backup" with
    /// what it last found; the rate it reads at is the card's foot.
    @ViewBuilder
    private func recovery(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.recoveryHeading.isEmpty, !model.keyHeading.isEmpty || !model.checkLabel.isEmpty {
            group(model.recoveryHeading) {
                if !model.keyHeading.isEmpty {
                    let row = linkRow(
                        tile: "Key",
                        title: model.keyHeading,
                        detail: model.keySummary,
                        detailWarns: model.keyWarning,
                        chevron: !model.keyShowLabel.isEmpty
                    )
                    if !model.keyShowLabel.isEmpty {
                        Button { open(model.keyShow) } label: { row }
                            .buttonStyle(.plain)
                            .accessibilityLabel("\(model.keyHeading). \(model.keySummary)")
                            .accessibilityIdentifier("backup-key-summary")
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
            }
            if !model.checkRate.isEmpty {
                sentence(model.checkRate, id: "backup-check-rate")
                    .padding(.top, 8)
                    .padding(.horizontal, 16)
            }
        }
    }

    /// "RECOVERY KEY" at the page's end (BackupSettingsEnd): the key's sentence, "Show recovery
    /// key", and the keychain link.
    @ViewBuilder
    private func recoveryKey(_ model: Centraid_Core_V1_BackupHomeData) -> some View {
        if !model.keyHeading.isEmpty {
            group(model.keyHeading) {
                Text(Self.unitsJoined(model.keyLine))
                    .kitType(.row)
                    .foregroundStyle(model.keyWarning ? StateColor.amber.text : Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("backup-key-line")
                if !model.keyShowLabel.isEmpty {
                    hairline()
                    Button { open(model.keyShow) } label: {
                        linkRow(tile: "Key", title: model.keyShowLabel)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-show-key")
                }
                if !model.keySyncLabel.isEmpty {
                    hairline()
                    Button {
                        send(event { $0.setKeySync = .with { $0.on = !model.keySynced } })
                    } label: {
                        HStack(spacing: 12) {
                            CentraidIconView(iconKey: "Cloud", tint: StateColor.green.text, size: 16)
                                .frame(width: 32, height: 32)
                                .background(
                                    StateColor.green.text.opacity(0.14),
                                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                                )
                                .accessibilityHidden(true)
                            Text(model.keySyncLabel).kitType(.row).foregroundStyle(Surface.ink)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("backup-key-sync")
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

/// THE RULE'S CHOICE MARK (BackupSettingsEnd): a hairline ring, and for the one picked an ink disc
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
