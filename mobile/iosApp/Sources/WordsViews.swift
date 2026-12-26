import PhotosUI
import SwiftUI
import UIKit

// THE 24 WORDS, DRAWN (#1047 E2, restyled for #1173). Two screens over the shared machines:
// `words.make` (`WordsMakeState`) and `words.enter` (`WordsEnterState`), drawn from Rust's view state.
//
// **THESE VIEWS DECIDE NOTHING.** Every phase, every word a member reads, when
// the primary control opens and what a verdict says arrive in the state;
// the views draw it and forward events. What is theirs is what only a view
// can do — `screen.proto`'s three platform duties for the words:
//
// 1. While `secure` is set the screen is shielded from capture: the content
//    is drawn inside a secure text field's canvas (`CaptureProof`), which iOS
//    leaves out of screenshots and recordings; a cover is drawn while the
//    screen is being captured (`UIScreen.capturedDidChangeNotification`) and
//    whenever the scene is not active, so the app-switcher snapshot iOS keeps
//    holds no word. The root mask (`CentraidApp`) does not reach a sheet —
//    a sheet is its own presentation layer — so this one is the sheet's own.
// 2. A word never reaches the clipboard: a shown word is plain text with
//    selection off and no context menu, and an entry field (`WordField`)
//    offers no edit menu at all — no paste, no copy, no cut, no drag out and
//    no drop in.
// 3. Every entry field turns off autocorrection, capitalisation, spell
//    checking, inline prediction and smart punctuation, takes the ASCII
//    keyboard and carries no `textContentType`, so the words do not land in a
//    keyboard's dictionary or AutoFill.
//
// THE LOOK (#1173, the RecoveryKey, RestoreWords and RestoreHeld boards): a page
// of cards in the ink. The words are white chips in three columns, a notice is a
// tinted callout, the leave control is a round X, and the answers sit at the foot in one
// stack: a tonal verb, then the ink one.

/// The three columns the words sit in, numbered across; one column from the reflow size, where a
/// word would otherwise be cut to its first letter.
private func wordColumns(_ size: DynamicTypeSize) -> [GridItem] {
    Array(repeating: GridItem(.flexible(), spacing: 8), count: size >= Theme.reflowSize ? 1 : 3)
}

// MARK: - words.make

/// MAKE A VAULT (`WordsMakeState`): the wait, a refusal, or the way to a restore. It never holds a word.
struct VaultWordsView: View {
    let state: Centraid_Core_V1_WordsMakeState
    let send: (Centraid_Core_V1_WordsMakeEvent) -> Void
    /// The screen is finished (made, left): the shell pops it.
    let onDone: () -> Void

    var body: some View {
        Group {
            if state.phase == .checking || state.phase == .making {
                VaultMakingView(title: state.title, line: state.body)
            } else {
                answers
            }
        }
        .onAppear { if state.finished { onDone() } }
        .onChange(of: state.finished) { _, finished in if finished { onDone() } }
    }

    private var answers: some View {
        WordsFrame(
            closeLabel: state.secondaryLabel,
            closeIdentifier: "words-make-secondary",
            onClose: { send(Self.event { $0.secondary = .init() }) },
            identifier: "words-make"
        ) {
            WordsHead(title: state.title, lead: state.body)
            WordsNotice(notice: state.notice)
        } footer: {
            if !state.primaryLabel.isEmpty {
                KitInkButton(label: state.primaryLabel) {
                    send(Self.event { $0.primary = .init() })
                }
                .disabled(!state.primaryEnabled)
                .accessibilityIdentifier("words-make-primary")
            }
            if !state.makeNewLabel.isEmpty {
                KitLink(label: state.makeNewLabel, tint: AppAccent.shell.text, identifier: "words-make-new") {
                    send(Self.event { $0.makeNew = .init() })
                }
                .frame(maxWidth: .infinity)
            }
            if !state.restoreLabel.isEmpty {
                KitInkButton(label: state.restoreLabel) {
                    send(Self.event { $0.restore = .init() })
                }
                .accessibilityIdentifier("words-make-restore")
            }
        }
    }

    static func event(_ build: (inout Centraid_Core_V1_WordsMakeEvent) -> Void) -> Centraid_Core_V1_WordsMakeEvent {
        var event = Centraid_Core_V1_WordsMakeEvent()
        build(&event)
        return event
    }
}

private struct VaultMakingView: View {
    let title: String
    let line: String

    var body: some View {
        ViewThatFits(in: .vertical) {
            page
            ScrollView { page }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Surface.page)
    }

    private var page: some View {
        VStack(spacing: 6) {
            CourtyardLoader(size: 128)
                .accessibilityHidden(true)
                .padding(.bottom, 26)
            Text(title)
                .kitType(.section)
                .foregroundStyle(Surface.ink)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("words-making")
            Text(line)
                .kitType(.row)
                .foregroundStyle(Surface.body)
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .padding(32)
    }
}

// MARK: - words.enter

/// TYPE THE 24 WORDS BACK (`WordsEntryState`): a restore onto this phone, or
/// this phone's own vaults given their key again (Locker's wall).
struct WordsEntryView: View {
    let state: Centraid_Core_V1_WordsEnterState
    let send: (Centraid_Core_V1_WordsEnterEvent) -> Void
    let onDone: () -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.colorScheme) private var scheme
    @State private var focus: UInt32?
    /// The last word was finished: the keyboard goes back to a word that is not on the list.
    @State private var finishing = false
    @State private var scanning = false
    @State private var choosingPhoto = false
    @State private var photo: PhotosPickerItem?

    private var held: Bool { !state.heldFound.isEmpty }

    var body: some View {
        let working = state.phase == .working
        let answering = state.phase == .offer || state.phase == .stopped
        WordsShield(secure: state.secure) {
            WordsFrame(
                closeLabel: state.secondaryLabel,
                closeIdentifier: "words-enter-secondary",
                onClose: {
                    focus = nil
                    send(Self.event { $0.secondary = .init() })
                },
                identifier: "words-enter",
                dismissesKeyboard: true,
                focusedID: focus.map { "words-cell-\($0)" },
                notice: state.notice
            ) {
                if state.hasCourtyard {
                    CourtyardMark(state.courtyard, size: 120)
                        .frame(maxWidth: .infinity)
                        .padding(.top, 24)
                        .accessibilityHidden(true)
                }
                WordsHead(title: state.title, lead: state.body, centered: state.hasCourtyard, small: !state.cells.isEmpty)
                WordsNotice(notice: state.notice, revealsField: false)

                if !state.steps.isEmpty {
                    WordsRestoreSteps(steps: state.steps)
                }
                // A HELD KEY IS ALREADY HERE: say so, and where it came from.
                if held {
                    WordsFoundCard(icon: "Key", found: state.heldFound, place: state.heldPlace, identifier: "words-held-found")
                }

                // OFFER: which backup opens and which does not, one card of rows.
                if !state.offerRows.isEmpty {
                    WordsOfferRows(rows: state.offerRows)
                }

                if !state.cells.isEmpty {
                    LazyVGrid(columns: wordColumns(dynamicTypeSize), spacing: 8) {
                        ForEach(state.cells, id: \.position) { cell in
                            EntryCell(
                                cell: cell,
                                focus: $focus,
                                onEdit: { text in
                                    send(Self.event { $0.typed = .with { $0.position = cell.position; $0.text = text } })
                                    // A SPACE IS HOW A MEMBER MOVES ON: the
                                    // keyboard goes to the cell after the
                                    // last word typed at once, not after the
                                    // machine's answer, so the next letter
                                    // lands where the member is looking.
                                    if text.contains(where: \.isWhitespace) {
                                        let words = text.split(whereSeparator: \.isWhitespace).count
                                        move(to: cell.position + UInt32(max(words, 1)))
                                    }
                                },
                                onReturn: { move(to: cell.position + 1) }
                            )
                            .id("words-cell-\(cell.position)")
                        }
                    }
                    .disabled(working)

                    // THE LIST WORDS THE FOCUSED CELL'S PREFIX COULD BE, each a tap that sends
                    // `WordsSuggestionPicked`: one row under the grid, for the cell being typed in.
                    if let cell = suggesting {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 8) {
                                ForEach(cell.suggestions, id: \.self) { word in
                                    KitChip(
                                        label: word,
                                        selected: false,
                                        identifier: "words-suggestion-\(cell.position)-\(word)"
                                    ) {
                                        send(Self.event { $0.picked = .with { $0.position = cell.position; $0.word = word } })
                                        move(to: cell.position + 1)
                                    }
                                }
                            }
                        }
                        .privacySensitive()
                    }
                }

                if !state.endpointLabel.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(state.endpointLabel)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .fixedSize(horizontal: false, vertical: true)
                        let beside = !state.scanLabel.isEmpty && !held
                        let layout = dynamicTypeSize >= Theme.reflowSize
                            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
                            : AnyLayout(HStackLayout(spacing: 8))
                        layout {
                            if state.codeSlots > 0 {
                                PairCodeField(
                                    value: state.endpoint,
                                    slots: Int(state.codeSlots),
                                    label: state.endpointPlaceholder,
                                    autofocus: false,
                                    identifier: "words-endpoint"
                                ) { text in
                                    send(Self.event { $0.endpoint = .with { $0.text = text } })
                                }
                                .wordsFocusTarget()
                            } else {
                                WordsFoundCard(icon: "Check", found: state.scannedLabel, place: state.scannedDevice, identifier: "words-scanned")
                            }
                            // THE CODE IS SCANNED AS WELL AS TYPED, as pairing's is. Beside the boxes while
                            // the words are typed; a held restore has the room for a full-width one in the
                            // footer.
                            if beside {
                                WordsScanSquare(label: state.scanLabel) { startScan() }
                            }
                        }
                    }
                    .disabled(working)
                }

                if !state.progress.isEmpty {
                    KitSpinner(label: state.progress)
                        .accessibilityIdentifier("words-progress")
                }
            } footer: {
                if !state.footer.isEmpty {
                    Text(state.footer)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity)
                        .accessibilityIdentifier("words-footer")
                }
                // LEAVE THE HELD SEED for the grid: a link, then the scan, then the verb.
                if !state.wordsLabel.isEmpty {
                    KitLink(label: state.wordsLabel, tint: AppAccent.shell.text, identifier: "words-use-words") {
                        send(Self.event { $0.useWords = .init() })
                    }
                    .frame(maxWidth: .infinity)
                    .foregroundStyle(AppAccent.shell.text)
                }
                if !state.anotherLabel.isEmpty, !answering {
                    KitLink(label: state.anotherLabel, tint: AppAccent.shell.text, identifier: "words-another") {
                        send(Self.event { $0.another = .init() })
                    }
                    .frame(maxWidth: .infinity)
                }
                // AN ANSWER TO WHAT THE RESTORE FOUND (RestoreOlder, RestoreNone, RestoreNewer,
                // RestoreUnfinished): the verb in the ink, another backup device outlined under it, and
                // the way out as a link.
                if answering {
                    // THE STOP BEFORE CHANGES NO BACKUP HOLDS ARE REPLACED (RestoreUnsent, #1301):
                    // Cancel is the easy key, tonal and first; Replace anyway is the outlined red
                    // one under it.
                    if state.primaryDestructive, !state.secondaryLabel.isEmpty {
                        WordsTonalButton(label: state.secondaryLabel, identifier: "words-enter-leave") {
                            send(Self.event { $0.secondary = .init() })
                        }
                    }
                    if !state.primaryLabel.isEmpty {
                        KitInkButton(label: state.primaryLabel, destructive: state.primaryDestructive, identifier: "words-enter-primary") {
                            send(Self.event { $0.primary = .init() })
                        }
                        .disabled(!state.primaryEnabled)
                    }
                    if !state.anotherLabel.isEmpty {
                        KitOutlineButton(label: state.anotherLabel) {
                            send(Self.event { $0.another = .init() })
                        }
                        .environment(\.inChoiceStack, true)
                        .background(Surface.card, in: KitPillShape())
                        .accessibilityIdentifier("words-another")
                    }
                    if !state.secondaryLabel.isEmpty, !state.primaryDestructive {
                        KitLink(label: state.secondaryLabel, tint: Surface.ink, identifier: "words-enter-leave") {
                            send(Self.event { $0.secondary = .init() })
                        }
                        .frame(maxWidth: .infinity)
                    }
                }
                if !state.scanLabel.isEmpty, held {
                    WordsTonalButton(label: state.scanLabel, iconKey: "Maximize", identifier: "words-scan") {
                        startScan()
                    }
                    .disabled(working)
                }
                if !state.primaryLabel.isEmpty, !answering {
                    KitInkButton(label: state.primaryLabel) {
                        focus = nil
                        send(Self.event { $0.primary = .init() })
                    }
                    .disabled(!state.primaryEnabled)
                    .accessibilityIdentifier("words-enter-primary")
                }
            }
            .fullScreenCover(isPresented: $scanning) {
                PairScanner(
                    photoLabel: state.photoLabel,
                    onRead: { payload in
                        scanning = false
                        send(Self.event { $0.scanned = .with { $0.payload = payload } })
                    },
                    onPhoto: {},
                    onUnread: {
                        scanning = false
                        send(Self.event { $0.unread = .init() })
                    },
                    onCancel: { scanning = false }
                )
                .ignoresSafeArea()
            }
            .photosPicker(isPresented: $choosingPhoto, selection: $photo, matching: .images)
            .onChange(of: photo) { _, item in
                guard let item else { return }
                photo = nil
                Task {
                    let data = try? await item.loadTransferable(type: Data.self)
                    let code = data.flatMap(PairPhotoReader.read)
                    await MainActor.run {
                        send(Self.event {
                            if let code {
                                $0.scanned = .with { $0.payload = code }
                            } else {
                                $0.unread = .init()
                            }
                        })
                    }
                }
            }
        }
        .onAppear {
            // WHAT THIS PHONE CAN SCAN WITH is the shell's to say, once.
            send(Self.event { $0.capability = .with { $0.camera = PairScanner.available } })
            if state.finished { onDone() }
            if state.phase == .entering, focus == nil, !state.cells.isEmpty { focus = 1 }
        }
        .onChange(of: state.finished) { _, finished in if finished { onDone() } }
        .onChange(of: state.phase) { _, phase in if phase != .entering { focus = nil } }
        .onChange(of: focus) { _, position in if position != nil { finishing = false } }
        .onChange(of: state.wrongPosition) { _, position in if finishing, position != 0 { focus = position } }
    }

    /// On to the next word, or after the last one back to a word that is not on the list.
    private func move(to next: UInt32) {
        if next <= 24 {
            focus = next
        } else {
            finishing = state.wrongPosition == 0
            focus = finishing ? nil : state.wrongPosition
        }
    }

    /// The camera, or the photo picker where there is none (`scan_camera`).
    private func startScan() {
        if state.scanCamera { scanning = true } else { choosingPhoto = true }
    }

    /// The cell whose list words show: the one being typed in, else the first that has any.
    private var suggesting: Centraid_Core_V1_WordEntry? {
        state.cells.first { $0.position == focus && !$0.suggestions.isEmpty }
            ?? state.cells.first { !$0.suggestions.isEmpty }
    }

    static func event(_ build: (inout Centraid_Core_V1_WordsEnterEvent) -> Void) -> Centraid_Core_V1_WordsEnterEvent {
        var event = Centraid_Core_V1_WordsEnterEvent()
        build(&event)
        return event
    }
}

/// One of the 24 cells: its number inside a white box, the field, and a mark on the edge: red
/// for a word that is not on the list, the ink for the cell being typed in.
private struct EntryCell: View {
    let cell: Centraid_Core_V1_WordEntry
    let focus: Binding<UInt32?>
    let onEdit: (String) -> Void
    let onReturn: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        let focused = focus.wrappedValue == cell.position
        let unknown = cell.mark == .unknown
        HStack(spacing: 6) {
            Text("\(cell.position)")
                .centraidType("mono")
                .foregroundStyle(Surface.meta)
                .accessibilityHidden(true)
            WordField(
                value: cell.typed,
                position: cell.position,
                spoken: cell.accessibilityLabel,
                identifier: "words-cell-\(cell.position)",
                focus: focus,
                font: Theme.uiFont("body", scheme, dynamicTypeSize),
                color: UIColor(Surface.ink),
                onEdit: onEdit,
                onReturn: onReturn
            )
        }
        .padding(.horizontal, 10)
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .wordsBox(
            border: unknown ? StateColor.red.text : (focused ? AppAccent.shell.text : Surface.border),
            width: unknown || focused ? 1.5 : CentraidGeometry.hairline
        )
    }
}

/// The card that says a recovery key is already on this phone, and where it came from.
private struct WordsFoundCard: View {
    let icon: String
    let found: String
    let place: String
    let identifier: String
    @Environment(\.colorScheme) private var scheme
    @ScaledMetric private var tile: CGFloat = 44

    var body: some View {
        let accent = AppAccent.shell
        let side = min(tile, 88)
        HStack(alignment: .top, spacing: 12) {
            CentraidIconView(iconKey: icon, tint: accent.text, size: (side * 20 / 44).rounded())
                .frame(width: side, height: side)
                .wordsBox(fill: accent.wash(dark: scheme == .dark), border: nil)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(found)
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                if !place.isEmpty {
                    Text(place)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .kitCard()
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(identifier)
    }
}

/// RESTORERECORDS: what is coming back, in order, the running step with its progress bar.
private struct WordsRestoreSteps: View {
    let steps: [Centraid_Core_V1_WordsRestoreStep]

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(steps.enumerated()), id: \.offset) { at, step in
                HStack(spacing: 12) {
                    if step.hasRoom {
                        CourtyardBar(step.room)
                            .frame(width: 32)
                    } else {
                        CentraidIconView(
                            iconKey: step.icon,
                            tint: step.active ? AppAccent.shell.onFill : Surface.ink,
                            size: 18
                        )
                        .frame(width: 32, height: 32)
                        .wordsBox(fill: step.active ? AppAccent.shell.fill : Surface.fill, border: nil)
                        .accessibilityHidden(true)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text(step.title)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                        if step.bar {
                            ProgressView(value: Double(min(step.milli, 1000)), total: 1000)
                                .tint(AppAccent.shell.fill)
                        }
                        if !step.detail.isEmpty {
                            Text(step.detail)
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Text(step.badge)
                        .kitType(.meta)
                        .foregroundStyle(step.active ? Surface.ink : Surface.meta)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .accessibilityElement(children: .combine)
                if at < steps.count - 1 {
                    KitHairline(inset: 12)
                }
            }
        }
        .kitCard()
        .padding(.top, 16)
        .accessibilityIdentifier("words-records")
    }
}

/// The vaults on their own recovery key, one white card of rows: an initial, then the name.
/// The backups a restore found: a check or a cross, the backup device, and what that backup came to.
private struct WordsOfferRows: View {
    let rows: [Centraid_Core_V1_WordsOfferRow]
    @ScaledMetric private var tile: CGFloat = 32

    var body: some View {
        let side = min(tile, 64)
        VStack(spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { at, row in
                HStack(alignment: .top, spacing: 12) {
                    CentraidIconView(
                        iconKey: row.icon.isEmpty ? (row.opens ? "Check" : "X") : row.icon,
                        tint: row.icon.isEmpty ? .white : Surface.ink,
                        size: (side * 18 / 32).rounded()
                    )
                    .frame(width: side, height: side)
                    .wordsBox(
                        fill: row.icon.isEmpty ? (row.opens ? StateColor.green.fill : StateColor.red.fill) : Surface.fill,
                        border: nil
                    )
                    .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.title)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                        if !row.detail.isEmpty {
                            Text(row.detail)
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .accessibilityElement(children: .combine)
                if at < rows.count - 1 {
                    KitHairline(inset: KitRowDivider.start(inset: 12, marks: [side]))
                }
            }
        }
        .kitCard()
        .accessibilityIdentifier("words-offer")
    }
}

// MARK: - words.show

/// SHOW THE RECOVERY KEY AGAIN (`WordsShowState`, #1047 E5), from the Backup
/// tab.
///
/// The owner check is Rust's to ask (the generic `OwnerCheck` effect, which the
/// store performs): ASK explains it and its primary raises it; after a refused
/// or cancelled check ASK is drawn again with why. The words reach the state only
/// in SHOW, behind the same shield words.make draws.
struct WordsShowView: View {
    let state: Centraid_Core_V1_WordsShowState
    let send: (Centraid_Core_V1_WordsShowEvent) -> Void
    let onDone: () -> Void

    var body: some View {
        WordsShield(secure: state.secure) {
            WordsFrame(
                closeLabel: state.secondaryLabel,
                closeIdentifier: "words-show-secondary",
                onClose: { send(Self.event { $0.secondary = .init() }) },
                identifier: "words-show"
            ) {
                WordsHead(title: state.title, lead: state.body)

                if !state.words.isEmpty {
                    VStack(alignment: .leading, spacing: 10) {
                        if state.groups.isEmpty {
                            ShownWords(cells: state.words)
                        } else {
                            ShownWordGroups(groups: state.groups)
                        }
                        if !state.besideWords.isEmpty {
                            Text(state.besideWords)
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("words-beside")
                        }
                    }
                }

                WordsNotice(notice: state.notice)

                if state.phase == .loading {
                    KitSpinner()
                        .frame(maxWidth: .infinity)
                        .accessibilityIdentifier("words-show-loading")
                }
            } footer: {
                if !state.saveLabel.isEmpty, !state.words.isEmpty {
                    WordsTonalButton(label: state.saveLabel, iconKey: "Download", identifier: "words-save-copy") {
                        send(Self.event { $0.saveCopy = .init() })
                    }
                }
                if !state.primaryLabel.isEmpty {
                    KitInkButton(label: state.primaryLabel) {
                        send(Self.event { $0.primary = .init() })
                    }
                    .accessibilityIdentifier("words-show-primary")
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(state.accessibilityLabel)
        }
        .sheet(
            isPresented: Binding(
                get: { state.hasSaveConfirm },
                set: { open in
                    if !open, state.hasSaveConfirm { send(Self.event { $0.saveCancelled = .init() }) }
                }
            )
        ) {
            ConfirmSheet(
                state.saveConfirm,
                onConfirm: { send(Self.event { $0.saveConfirmed = .init() }) },
                onDismiss: { send(Self.event { $0.saveCancelled = .init() }) }
            )
        }
        .onAppear { if state.finished { onDone() } }
        .onChange(of: state.finished) { _, finished in if finished { onDone() } }
        // A SWIPE AWAY drops the words (leaving the foreground does too, in Rust).
        .onDisappear { if !state.finished { send(Self.event { $0.dismissed = .init() }) } }
    }

    static func event(_ build: (inout Centraid_Core_V1_WordsShowEvent) -> Void) -> Centraid_Core_V1_WordsShowEvent {
        var event = Centraid_Core_V1_WordsShowEvent()
        build(&event)
        return event
    }
}

// MARK: - shared parts

/// THE WORDS PAGES' FRAME: a round X at the top leading edge (the screen's own leave control,
/// `secondary_label`, spoken as its label), the content scrolling, and the answers pinned at
/// the foot. With no leave control and no answers it is just the page.
struct WordsFrame<Content: View, Footer: View>: View {
    let closeLabel: String
    let closeIdentifier: String
    let onClose: () -> Void
    let identifier: String
    /// Off while the foot has the same key in words: a reader meets it once.
    var closeSpoken = true
    var dismissesKeyboard = false
    /// THE FIELD THE MEMBER IS IN, when the page knows it (a restore's grid cell); the page scrolls
    /// it into view. A page with one text field marks it `wordsFocusTarget()` instead and the
    /// keyboard's arrival brings that one into view.
    var focusedID: String?
    /// What was just said under the title: with no field in hand the page goes up to it.
    var notice = ""
    @ViewBuilder let content: () -> Content
    @ViewBuilder let footer: () -> Footer

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    /// THE ANSWERS SCROLL WITH THE PAGE AT ACCESSIBILITY SIZES (#1202): pinned, three full-width
    /// keys took most of the screen and left a sliver for the words, so the sentence was cut mid-line
    /// and "Pair" and the code field could not be reached. Under the content they are always
    /// reachable by scrolling.
    private var footerScrolls: Bool { dynamicTypeSize.isAccessibilitySize }

    /// THE KEYBOARD NEVER COVERS A FOCUSED FIELD (the kit's rule, #1202): the footer sits above the
    /// keys and the scroll above the footer, and the field the member is in is scrolled to the
    /// middle of what is left, so neither the keys nor the footer's buttons are over it.
    @State private var revealRequest = 0

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    content()
                    if footerScrolls {
                        VStack(spacing: 12) {
                            footer()
                        }
                        .padding(.top, 8)
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 12)
                .padding(.bottom, 16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            // THE ROUND X STANDS OVER THE SCROLL, ON THE PAGE'S OWN GROUND (#1202, S2-6): the heading
            // scrolls away behind it and stops at its edge, never sliding under the button.
            .safeAreaInset(edge: .top, spacing: 0) {
                if !closeLabel.isEmpty {
                    HStack {
                        Button(action: onClose) {
                            CentraidIconView(iconKey: "X", tint: Surface.ink, size: 16)
                                .frame(width: 44, height: 44)
                                .background(Surface.card, in: Circle())
                                .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                                .contentShape(Circle())
                        }
                        .buttonStyle(.plain)
                        // THE ID IS ON THE TAPPABLE ELEMENT ITSELF (#1202): one element that is the
                        // button, so a tap by its id lands, not only a tap by its words.
                        .accessibilityElement(children: .ignore)
                        .accessibilityAddTraits(.isButton)
                        .accessibilityLabel(closeLabel)
                        .accessibilityIdentifier(closeIdentifier)
                        .accessibilityHidden(!closeSpoken)
                        Spacer()
                    }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.top, 8)
                    .padding(.bottom, 4)
                    .background(Surface.page)
                }
            }
            .hardTopScrollEdge()
            .scrollDismissesKeyboard(dismissesKeyboard ? .interactively : .automatic)
            // A FIELD TAKEN WHILE THE KEYBOARD IS ALREADY UP sends no keyboard notification, so a
            // field asks for itself to be shown when it takes focus.
            .environment(\.wordsReveal, { revealRequest &+= 1 })
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardDidShowNotification)) { _ in
                revealRequest &+= 1
            }
            .onChange(of: focusedID) { _, id in
                if id == nil { revealRequest = 0 } else { revealRequest &+= 1 }
            }
            .onChange(of: notice) { _, said in
                if !said.isEmpty, focusedID == nil {
                    withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(WordsNotice.id, anchor: .center) }
                }
            }
            .task(id: revealRequest) {
                guard revealRequest != 0 else { return }
                // Wait for the keyboard to shrink the scroll view.
                try? await Task.sleep(for: .milliseconds(150))
                guard !Task.isCancelled else { return }
                let id = focusedID.map { AnyHashable($0) } ?? AnyHashable(WordsFocusTarget.id)
                withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(id, anchor: .center) }
            }
            }
            if !footerScrolls {
                VStack(spacing: 12) {
                    footer()
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.vertical, 12)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Surface.page.ignoresSafeArea())
        // THE ROUND X IS THE WAY OUT: with it drawn the stack's own back chevron would be a
        // second one (the board has a single control).
        .toolbar(closeLabel.isEmpty ? .automatic : .hidden, for: .navigationBar)
        // A CONTAINER, so its id names the page and does not spread over the buttons inside it
        // (the X's `…-secondary` and the footer's ids are their own).
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}

private struct WordsRevealKey: EnvironmentKey {
    static let defaultValue: @MainActor () -> Void = {}
}

extension EnvironmentValues {
    /// Asks the words frame around a field to scroll the focused field clear of the keyboard.
    var wordsReveal: @MainActor () -> Void {
        get { self[WordsRevealKey.self] }
        set { self[WordsRevealKey.self] = newValue }
    }
}

/// The id a page's one text field takes so the frame can scroll it clear of the keyboard.
enum WordsFocusTarget {
    static let id = "words-focus-target"
}

extension View {
    /// Mark this field as the one the frame scrolls into view when the keyboard comes up.
    func wordsFocusTarget() -> some View { id(WordsFocusTarget.id) }
}

struct WordsHead: View {
    let title: String
    let lead: String
    /// A badge page (PairDevice, PairDevicePaired) centres its title over the badge; the lead stays
    /// flush left under it.
    var centered = false
    /// The hero rung: a page whose title is long and whose field must stay above the keys.
    var small = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !title.isEmpty {
                Text(title)
                    .kitType(small ? .hero : .restoreTitle)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .multilineTextAlignment(centered ? .center : .leading)
                    .frame(maxWidth: centered ? .infinity : nil)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("words-title")
            }
            if !lead.isEmpty {
                KitQuotedSentence(text: lead, centered: centered && !small)
                    .kitType(.row)
                    .foregroundStyle(Surface.body)
                    .frame(maxWidth: centered && !small ? .infinity : nil)
            }
        }
        .frame(maxWidth: centered ? .infinity : nil, alignment: .leading)
    }
}

/// A SENTENCE ABOUT A STATE on a pale ground of that state's colour, with its mark: a red one
/// for what went wrong, an amber one for what the member should do.
struct WordsCallout: View {
    let text: String
    let state: StateColor
    var identifier = ""

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            CentraidIconView(iconKey: "AlertCircle", tint: state.text, size: 18)
                .padding(.top, 1)
                .accessibilityHidden(true)
            Text(text)
                .kitType(.row)
                .foregroundStyle(state == .red ? Surface.ink : state.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wordsBox(fill: state.tint, border: nil)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(identifier)
    }
}

struct WordsNotice: View {
    static let id = "words-notice-shown"

    let notice: String
    /// Bring the page's one field into view with it; off where the page goes to the notice instead.
    var revealsField = true

    @Environment(\.wordsReveal) private var reveal

    var body: some View {
        if !notice.isEmpty {
            WordsCallout(text: notice, state: .red, identifier: "words-notice")
                .id(Self.id)
                .onAppear { if revealsField { reveal() } }
        }
    }
}

/// A SECOND VERB IN THE INK: the ink over its own pale ground, full width,
/// beside the one ink button ("Save a copy", "Scan QR code", "Try again").
struct WordsTonalButton: View {
    let label: String
    var iconKey: String? = nil
    var identifier = ""
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        let accent = AppAccent.shell
        Button(action: action) {
            HStack(spacing: 8) {
                if let iconKey {
                    CentraidIconView(iconKey: iconKey, tint: enabled ? accent.text : Surface.meta, size: 16)
                }
                Text(label)
                    .kitType(.key)
            }
            .foregroundStyle(enabled ? accent.text : Surface.meta)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
            .background(accent.wash(dark: scheme == .dark), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
    }
}

/// THE SCAN CONTROL BESIDE THE CODE'S FIELD: a square tonal key with the viewfinder, its words
/// spoken, not drawn.
private struct WordsScanSquare: View {
    let label: String
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let accent = AppAccent.shell
        Button(action: action) {
            CentraidIconView(iconKey: "Maximize", tint: accent.text, size: 20)
                .frame(width: 56, height: 56)
                .wordsBox(fill: accent.wash(dark: scheme == .dark), border: nil)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier("words-scan")
    }
}

/// A BOX OF THE WORDS PAGES: the control radius from the token scale, white by default with a
/// hairline edge; a pale ground (a state, a tint) passes its fill and no edge.
private struct WordsBox: ViewModifier {
    var fill: Color
    var border: Color?
    var width: CGFloat

    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.radius("lg", scheme), style: .continuous)
        content
            .background(fill, in: shape)
            .overlay {
                if let border { shape.strokeBorder(border, lineWidth: width) }
            }
    }
}

extension View {
    fileprivate func wordsBox(
        fill: Color = Surface.card,
        border: Color? = Surface.border,
        width: CGFloat = CentraidGeometry.hairline
    ) -> some View {
        modifier(WordsBox(fill: fill, border: border, width: width))
    }
}

/// THE WORDS, SHOWN ONCE: numbered across three columns, each a white chip. Plain text with
/// selection off and no menu — nothing here can put a word on the clipboard.
private struct ShownWords: View {
    let cells: [Centraid_Core_V1_WordCell]
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        LazyVGrid(columns: wordColumns(dynamicTypeSize), spacing: 8) {
            ForEach(cells, id: \.position) { cell in
                HStack(spacing: 6) {
                    Text("\(cell.position)")
                        .centraidType("mono")
                        .foregroundStyle(Surface.meta)
                    Text(cell.word)
                        .kitType(.key)
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                }
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                .wordsBox()
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(cell.accessibilityLabel)
                .accessibilityIdentifier("words-word-\(cell.position)")
            }
        }
        .textSelection(.disabled)
        .privacySensitive()
        .accessibilityIdentifier("words-shown")
    }
}

/// THE 24 WORDS IN FOUR ROOMS OF SIX (RecoveryKey): a card a room, its mark small beside "Words 1–6",
/// the six words in three columns numbered as they are in the key. Same shield as the flat list:
/// plain text, no selection, nothing a clipboard can take.
private struct ShownWordGroups: View {
    let groups: [Centraid_Core_V1_WordsGroup]

    @Environment(\.dynamicTypeSize) private var typeSize

    private var columns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 8), count: typeSize.isAccessibilitySize ? 1 : 3)
    }

    var body: some View {
        VStack(spacing: 6) {
            ForEach(Array(groups.enumerated()), id: \.offset) { _, group in
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 8) {
                        CourtyardMark(group.mark, size: 22)
                        Text(group.label)
                            .kitType(.meta)
                            .kitStrong()
                            .foregroundStyle(Surface.meta)
                    }
                    .accessibilityElement(children: .combine)
                    LazyVGrid(columns: columns, spacing: 0) {
                        ForEach(group.words, id: \.position) { cell in
                            HStack(alignment: .firstTextBaseline, spacing: 6) {
                                Text("\(cell.position)")
                                    .centraidType("mono")
                                    .foregroundStyle(Surface.meta)
                                    .frame(minWidth: 18, alignment: .trailing)
                                Text(cell.word)
                                    .kitType(.key)
                                    .foregroundStyle(Surface.ink)
                                    .lineLimit(1)
                                    .minimumScaleFactor(0.6)
                            }
                            .padding(.vertical, 3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(cell.accessibilityLabel)
                            .accessibilityIdentifier("words-word-\(cell.position)")
                        }
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .kitBorderedCard()
            }
        }
        .textSelection(.disabled)
        .privacySensitive()
        .accessibilityIdentifier("words-shown")
    }
}

// MARK: - the word field (duties 2 and 3)

/// A FIELD FOR ONE WORD, with nothing a keyboard could learn from and no
/// menu that could paste or copy.
///
struct WordField: UIViewRepresentable {
    let value: String
    let position: UInt32
    let spoken: String
    let identifier: String
    let focus: Binding<UInt32?>
    let font: UIFont
    let color: UIColor
    let onEdit: (String) -> Void
    let onReturn: () -> Void

    func makeUIView(context: Context) -> WordTextField {
        let field = WordTextField()
        field.font = font
        field.textColor = color
        // DUTY 3: nothing the keyboard may learn or complete from.
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.spellCheckingType = .no
        field.smartQuotesType = .no
        field.smartDashesType = .no
        field.smartInsertDeleteType = .no
        field.inlinePredictionType = .no
        field.keyboardType = .asciiCapable
        // No `textContentType`: AutoFill must not offer, or keep, a word.
        field.returnKeyType = .next
        field.inputAssistantItem.leadingBarButtonGroups = []
        field.inputAssistantItem.trailingBarButtonGroups = []
        // DUTY 2: no drag out, no drop in.
        field.textDragInteraction?.isEnabled = false
        field.textDropDelegate = context.coordinator
        field.pasteConfiguration = nil
        field.accessibilityLabel = spoken
        field.accessibilityIdentifier = identifier
        field.delegate = context.coordinator
        field.addTarget(context.coordinator, action: #selector(Coordinator.changed(_:)), for: .editingChanged)
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.text = value
        context.coordinator.sent = [value]
        return field
    }

    func updateUIView(_ field: WordTextField, context: Context) {
        let coordinator = context.coordinator
        coordinator.parent = self
        let shown = field.text ?? ""
        if shown == value {
            coordinator.sent = [value]
        } else if !coordinator.sent.contains(value) || Self.keptWord(of: shown) == value {
            // THE SECOND CLAUSE IS A RUN THIS CELL SPREAD. Typing
            // "abandon ability …" sent "abandon" on its way to the space, so
            // the machine's answer — this cell keeps "abandon" and the rest go
            // on — looked like a stale echo of that keystroke and the cell kept
            // showing the whole run (#1047 E5). A cell holds one word, so text
            // with a separator in it is never what it rests on: the machine's
            // kept word replaces it.
            field.text = value
            coordinator.sent = [value]
        }
        field.isEnabled = context.environment.isEnabled
        // THE FONT FOLLOWS THE SYSTEM TEXT SIZE: `makeUIView` set it once, and a
        // setting changed while the field is on screen arrives here.
        if field.font != font { field.font = font }
        // FOCUS MOVES ON A CHANGE, NEVER ON A RE-RENDER. A cell that took the
        // keyboard back whenever `focus` still named it stole it from the
        // endpoint field on its first keystroke — that edit re-renders every
        // cell — and the rest of the address landed in a word cell (#1047 E5,
        // seen on the simulator).
        let wanted = focus.wrappedValue
        defer { coordinator.appliedFocus = wanted }
        guard wanted != coordinator.appliedFocus else { return }
        if wanted == position, !field.isFirstResponder {
            DispatchQueue.main.async { field.becomeFirstResponder() }
        } else if wanted == nil, field.isFirstResponder {
            DispatchQueue.main.async { field.resignFirstResponder() }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(parent: self) }

    /// The word the machine keeps in this cell when `text` runs on past it:
    /// everything before the first space, newline or tab, split exactly as
    /// `WordsEntry`'s `spread` splits. Nil when `text` is one word.
    nonisolated static func keptWord(of text: String) -> String? {
        let parts = text.split(
            omittingEmptySubsequences: false,
            whereSeparator: { $0 == " " || $0 == "\n" || $0 == "\t" }
        )
        return parts.count > 1 ? String(parts[0]) : nil
    }

    final class Coordinator: NSObject, UITextFieldDelegate, UITextDropDelegate {
        var parent: WordField
        /// What this field sent since it last agreed with the machine.
        var sent: Set<String> = []
        /// The `focus` this field last acted on (see `updateUIView`).
        var appliedFocus: UInt32?

        init(parent: WordField) { self.parent = parent }

        @objc func changed(_ field: UITextField) {
            let text = field.text ?? ""
            sent.insert(text)
            parent.onEdit(text)
        }

        func textFieldDidBeginEditing(_ field: UITextField) {
            appliedFocus = parent.position
            if parent.focus.wrappedValue != parent.position { parent.focus.wrappedValue = parent.position }
        }

        /// A word left is sent once more as it stands: the machine judges it only then.
        func textFieldDidEndEditing(_ field: UITextField) {
            let text = field.text ?? ""
            if !text.isEmpty, WordField.keptWord(of: text) == nil { parent.onEdit(text) }
        }

        func textFieldShouldReturn(_ field: UITextField) -> Bool {
            parent.onReturn()
            return false
        }

        func textDroppableView(_ view: UIView & UITextDroppable, proposalForDrop drop: UITextDropRequest) -> UITextDropProposal {
            UITextDropProposal(operation: .cancel)
        }
    }
}

/// A text field with NO edit menu: no paste (the clipboard is never read
/// into a word), no copy or cut (a word is never put on it), no share, no
/// look-up and no Scan Text.
final class WordTextField: UITextField {
    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool { false }

    override func paste(_ sender: Any?) {}

    override func copy(_ sender: Any?) {}

    override func cut(_ sender: Any?) {}
}

// MARK: - the shield (duty 1)

/// SHIELD THE SCREEN while `secure` is set: capture-proof content, and a cover
/// while the screen is being recorded or mirrored, or the scene is not active.
struct WordsShield<Content: View>: View {
    let secure: Bool
    /// A scrolling detail page lets its scroll view run to the screen's foot: the capture-proof
    /// host is laid out inside the safe area, so the scroll content stopped at a hard edge above
    /// the home indicator (#1202). The inset it gives up is handed to the page as `shieldBottomInset`.
    var bleedsBottom = false
    @ViewBuilder let content: () -> Content

    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.roomsCovered) private var roomsCovered
    @State private var captured = WordsShieldCapture.now
    @State private var foot: CGFloat = 0

    var body: some View {
        Group {
            if secure, bleedsBottom {
                CaptureProof(content: content().environment(\.shieldBottomInset, foot))
                    .ignoresSafeArea(.container, edges: .bottom)
                    .toolbar(barHidden, for: .navigationBar)
            } else if secure {
                CaptureProof(content: content())
                    .toolbar(barHidden, for: .navigationBar)
            } else {
                content()
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.safeAreaInsets.bottom } action: { foot = $0 }
        // THE PAGE FILLS THE SCREEN: the capture-proof host is laid out inside the safe area, so
        // its own background leaves a band at the top and the foot.
        .background(Surface.page.ignoresSafeArea())
        .overlay {
            if covered {
                ZStack {
                    Surface.page
                    CentraidIconView(iconKey: "Lock", tint: Surface.meta, size: 44)
                }
                .ignoresSafeArea()
                .accessibilityHidden(true)
                .accessibilityIdentifier("words-cover")
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { note in
            captured = (note.object as? UIScreen)?.isCaptured ?? WordsShieldCapture.now
        }
        // THE CAPTURE STATE IS READ AGAIN WHENEVER THE SCENE MOVES (#1202): a capture notification
        // that was missed while the owner check was up must not keep the cover there.
        .onChange(of: scenePhase) { _, _ in captured = WordsShieldCapture.now }
    }

    /// Set on a secure page alone: it wins over what the page inside asks for, and a page with its own
    /// header would get the system's bar back.
    private var barHidden: Visibility { covered || roomsCovered ? .hidden : .automatic }

    private var covered: Bool {
        Self.covers(secure: secure, captured: captured, active: scenePhase == .active)
    }

    /// WHEN THE CONTENT IS COVERED: only while it is secure, and the screen is being captured or the
    /// scene is not the active one. A page that is not secure is never covered.
    static func covers(secure: Bool, captured: Bool, active: Bool) -> Bool {
        secure && (captured || !active)
    }
}

private struct ShieldBottomInsetKey: EnvironmentKey {
    static let defaultValue: CGFloat = 0
}

extension EnvironmentValues {
    /// The bottom safe-area inset a bleeding `WordsShield` gave up; a scroll view inside adds it to
    /// its own foot padding so the last row clears the home indicator.
    var shieldBottomInset: CGFloat {
        get { self[ShieldBottomInsetKey.self] }
        set { self[ShieldBottomInsetKey.self] = newValue }
    }
}

private struct ShieldFoot: ViewModifier {
    @Environment(\.shieldBottomInset) private var inset

    func body(content: Content) -> some View { content.padding(.bottom, inset) }
}

extension View {
    /// Pads the foot of a scroll page by the inset a bleeding `WordsShield` gave up.
    func shieldFoot() -> some View { modifier(ShieldFoot()) }
}

enum WordsShieldCapture {
    /// Whether any screen this app draws on is being recorded or mirrored.
    @MainActor static var now: Bool {
        UIApplication.shared.connectedScenes
            .compactMap { ($0 as? UIWindowScene)?.screen.isCaptured }
            .contains(true)
    }
}

/// CONTENT A SCREENSHOT OR A RECORDING DOES NOT SEE.
///
/// A secure text field draws its text into a canvas view whose layer the
/// system leaves out of every capture — screenshots, screen recording,
/// AirPlay. That canvas is lifted out of a secure field and the SwiftUI
/// content is hosted inside it, so the whole screen inherits the exclusion
/// while staying interactive. When a future UIKit no longer has the canvas,
/// the content is hosted plainly and the capture cover in `WordsShield` is
/// what remains (it still blanks recordings; a still screenshot is then not
/// prevented).
struct CaptureProof<Content: View>: UIViewRepresentable {
    let content: Content

    func makeUIView(context: Context) -> CaptureProofView {
        CaptureProofView(root: AnyView(content))
    }

    func updateUIView(_ view: CaptureProofView, context: Context) {
        view.host.rootView = AnyView(content)
    }
}

final class CaptureProofView: UIView {
    let host: UIHostingController<AnyView>
    private let field = UITextField()

    init(root: AnyView) {
        host = UIHostingController(rootView: root)
        super.init(frame: .zero)
        // THE OUTER VIEW ALREADY MOVES FOR THE KEYBOARD AND THE SAFE AREA; an
        // inner host that did it again would double both.
        host.safeAreaRegions = []
        host.view.backgroundColor = .clear
        backgroundColor = .clear

        field.isSecureTextEntry = true
        field.layoutIfNeeded()
        let canvas = field.subviews.first { String(describing: type(of: $0)).contains("Canvas") }
            ?? field.subviews.first
            ?? UIView()
        canvas.removeFromSuperview()
        canvas.subviews.forEach { $0.removeFromSuperview() }
        canvas.isUserInteractionEnabled = true
        canvas.backgroundColor = .clear
        canvas.translatesAutoresizingMaskIntoConstraints = false
        addSubview(canvas)
        host.view.translatesAutoresizingMaskIntoConstraints = false
        canvas.addSubview(host.view)
        NSLayoutConstraint.activate([
            canvas.leadingAnchor.constraint(equalTo: leadingAnchor),
            canvas.trailingAnchor.constraint(equalTo: trailingAnchor),
            canvas.topAnchor.constraint(equalTo: topAnchor),
            canvas.bottomAnchor.constraint(equalTo: bottomAnchor),
            host.view.leadingAnchor.constraint(equalTo: canvas.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: canvas.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: canvas.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: canvas.bottomAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }
}
