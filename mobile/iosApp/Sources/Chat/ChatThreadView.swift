import SwiftUI
import UIKit

private struct ChatSelection: Identifiable {
    let id = UUID()
    let text: String
}

/// Chat's conversation (`PartChatThread`, `Chat*` boards): the plain page with the member's words in
/// tinted bubbles and the answers as prose, then the composer pinned above the shell's band. Rust states
/// every word, selector and state; this draws them and keeps the reader where they are.
struct RoomChatThreadBlock: View {
    let thread: Centraid_Core_V1_RoomChatThread
    let callbacks: RoomCallbacks

    @State private var draft = ""
    @State private var sync = RoomTextSync()
    @State private var atBottom = true
    @State private var layout = ChatLayoutBox()
    @State private var viewportHeight: CGFloat = 0
    @State private var dictation = ChatDictation()
    @State private var reader = ChatReader()
    @State private var voice = false
    @State private var waiting = false
    @State private var voiceFailed = false
    @State private var previousAnswer: String?
    @State private var session = 0
    @State private var knownQuestion: String?
    @State private var padLastExchange = false
    @State private var selection: ChatSelection?
    @Environment(\.chatStatus) private var status
    @Environment(\.scenePhase) private var phase
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let bottomID = "chat-bottom"
    private static let scrollSpace = "chat-scroll"

    private var onTap: (String) -> Void { callbacks.tap }

    private var pending: Bool {
        guard let last = thread.messages.last, last.hasChange else { return false }
        return last.change.state == .proposed || last.change.state == .needsInput
    }

    private var environment: ChatMessageEnvironment {
        ChatMessageEnvironment(
            callbacks: callbacks,
            reader: reader,
            dictating: dictation.listening,
            selectText: { selection = ChatSelection(text: $0) },
            share: { ChatShare.present($0) }
        )
    }

    private var tailStart: Int {
        thread.messages.lastIndex(where: \.mine) ?? thread.messages.count
    }

    private var emptyCanvas: Bool { thread.messages.isEmpty && !thread.hasEarlier }

    var body: some View {
        Group {
            if emptyCanvas {
                emptyBody.safeAreaInset(edge: .bottom, spacing: 0) { foot(nil) }
            } else {
                threadBody
            }
        }
        .sheet(item: $selection) { item in
            ChatSelectTextSheet(text: item.text)
        }
        .onDisappear { endVoice() }
        .onChange(of: phase) { _, phase in
            if phase == .background { endVoice() }
            if phase == .inactive { reader.stop() }
        }
        .onChange(of: pending) { _, pending in if pending && voice { endVoice() } }
        .onChange(of: thread.hasComposer) { _, present in if !present { endVoice() } }
        .onChange(of: thread.composer.error) { _, error in if voice && !error.isEmpty { endVoice() } }
        .onChange(of: thread.messages.last?.key) { _, _ in speakAnswer() }
        .onChange(of: thread.messages.last?.streaming) { was, streaming in
            speakAnswer()
            if was == true, streaming == false, let text = thread.messages.last?.text, !text.isEmpty {
                UIAccessibility.post(notification: .announcement, argument: text)
            }
        }
        .onChange(of: dictation.listening) { _, listening in if listening { reader.stop() } }
        .onAppear {
            draft = ChatDraft.appear(remote: thread.composer.draft.value, acceptedSeq: thread.composer.draft.acceptedSeq, sync: &sync, local: draft)
        }
        .onChange(of: thread.composer.draft.value) { _, remote in adoptDraft(remote) }
        .onChange(of: thread.composer.draft.acceptedSeq) { _, _ in adoptDraft(thread.composer.draft.value) }
        // A refused question can come back before a frame drew the cleared draft: the same words, a later count.
        .onChange(of: thread.composer.draft.rev) { _, _ in adoptDraft(thread.composer.draft.value) }
    }

    /// A new chat: the greeting centred in what the foot leaves free; during setup it stands in the upper
    /// part with the starters right under it.
    private var startersInPage: Bool { thread.hasSetup || typeSize.isAccessibilitySize }

    private var setupInPage: Bool { thread.hasSetup && typeSize.isAccessibilitySize }

    private var emptyBody: some View {
        GeometryReader { geometry in
            ScrollView {
                VStack(spacing: 0) {
                    if startersInPage {
                        if thread.hasGreeting { ChatGreetingView(greeting: thread.greeting).padding(.top, thread.hasSetup ? 48 : 24) }
                        if setupInPage { ChatSetupCard(setup: thread.setup, onTap: onTap).padding(.top, 28) }
                        ChatStartersView(starters: thread.starters, onTap: onTap).padding(.top, 28)
                        Spacer(minLength: 0)
                    } else {
                        Spacer(minLength: 0)
                        if thread.hasGreeting { ChatGreetingView(greeting: thread.greeting) }
                        Spacer(minLength: 0)
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.bottom, 8)
                .frame(maxWidth: .infinity, minHeight: geometry.size.height)
            }
            .scrollDismissesKeyboard(.interactively)
        }
    }

    private var threadBody: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 16) {
                    if thread.hasEarlier {
                        ChatReplyChips(choices: [thread.earlier], onTap: onTap)
                    }
                    ForEach(thread.messages[..<tailStart], id: \.key) { message in
                        ChatMessageView(message: message, env: environment).id(message.key)
                    }
                    VStack(alignment: .leading, spacing: 16) {
                        ForEach(thread.messages[tailStart...], id: \.key) { message in
                            ChatMessageView(message: message, env: environment).id(message.key)
                        }
                    }
                    .background(GeometryReader { geometry in
                        Color.clear.preference(key: ChatTextEndKey.self, value: geometry.frame(in: .named(Self.scrollSpace)).maxY)
                    })
                    .frame(minHeight: padLastExchange ? max(0, viewportHeight - 32) : 0, alignment: .top)
                    if setupInPage { ChatSetupCard(setup: thread.setup, onTap: onTap) }
                    Color.clear.frame(height: 1).id(Self.bottomID)
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 8)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            }
            .coordinateSpace(name: Self.scrollSpace)
            .background(GeometryReader { geometry in
                Color.clear
                    .onAppear { measured(geometry.size.height, geometry.safeAreaInsets.top) }
                    .onChange(of: geometry.size.height) { _, height in measured(height, geometry.safeAreaInsets.top) }
                    .onChange(of: geometry.safeAreaInsets.top) { _, top in measured(geometry.size.height, top) }
            })
            .onPreferenceChange(ChatTextEndKey.self) { edge in
                layout.edge = edge
                refreshBottom()
            }
            .scrollDismissesKeyboard(.interactively)
            .onAppear {
                knownQuestion = ChatThreadScroll.lastQuestionKey(thread.messages)
                proxy.scrollTo(Self.bottomID, anchor: .bottom)
            }
            .onChange(of: thread.messages.last?.text) { _, _ in
                if ChatThreadScroll.followsBottom(atBottom: atBottom, held: layout.held, streaming: thread.messages.last?.streaming == true) {
                    proxy.scrollTo(Self.bottomID, anchor: .bottom)
                }
            }
            .onChange(of: ChatThreadScroll.lastQuestionKey(thread.messages)) { _, key in
                guard let key, key != knownQuestion else { return }
                land(key, proxy)
            }
            .onChange(of: thread.composer.streaming) { _, streaming in
                if streaming, let key = ChatThreadScroll.lastQuestionKey(thread.messages) { land(key, proxy) }
            }
            .onChange(of: thread.messages.first?.key) { previous, _ in
                if let previous, thread.messages.contains(where: { $0.key == previous }) {
                    proxy.scrollTo(previous, anchor: layout.topAnchor)
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                foot {
                    layout.held = false
                    withAnimation(reduceMotion ? nil : .default) { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
                }
            }
        }
    }

    /// A turn began: the question goes to the top of the viewport, with room under it for the answer.
    private func land(_ key: String, _ proxy: ScrollViewProxy) {
        knownQuestion = key
        padLastExchange = true
        layout.held = true
        DispatchQueue.main.async {
            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.25)) {
                proxy.scrollTo(key, anchor: layout.topAnchor)
            }
        }
    }

    /// What layout reports is kept off the view's state: only a change the view draws (a new viewport height,
    /// whether the reader is at the bottom) is written back, so layout never schedules the layout that made it.
    private func measured(_ height: CGFloat, _ top: CGFloat) {
        layout.viewport = height
        layout.top = top
        if abs(height - viewportHeight) > 0.5 { viewportHeight = height }
        refreshBottom()
    }

    private func refreshBottom() {
        let near = layout.edge <= layout.viewport + 40
        if near != atBottom { atBottom = near }
    }

    // MARK: foot

    @ViewBuilder
    private func foot(_ toLatest: (() -> Void)?) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if !thread.starters.isEmpty, !startersInPage {
                ChatStartersView(starters: thread.starters, onTap: onTap)
            }
            if thread.hasBanner { ChatBannerView(banner: thread.banner, onTap: onTap) }
            if thread.hasSetup, !setupInPage { ChatSetupCard(setup: thread.setup, onTap: onTap) }
            if thread.hasComposer { composerArea(thread.composer) }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 4)
        .padding(.bottom, 8)
        .background(Surface.plainPage.opacity(0.94).ignoresSafeArea(edges: .bottom))
        .overlay(alignment: .top) {
            VStack(spacing: 0) {
                latestKey(toLatest)
                if let status { RoomStatusLineView(status: status, onTap: onTap) }
            }
            .alignmentGuide(.top) { $0[.bottom] + 4 }
        }
    }

    @ViewBuilder
    private func latestKey(_ toLatest: (() -> Void)?) -> some View {
        if let toLatest, !atBottom, !thread.latestLabel.isEmpty, !thread.messages.isEmpty {
            Button(action: toLatest) {
                CentraidIconView(iconKey: "ArrowDown", tint: Surface.ink, size: 18)
                    .frame(width: 44, height: 44)
                    .background(Surface.card, in: Circle())
                    .overlay(Circle().stroke(Surface.border, lineWidth: 1))
                    .shadow(color: .black.opacity(0.12), radius: 7, y: 4)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(thread.latestLabel)
            .accessibilityIdentifier("chat-latest")
        }
    }

    @ViewBuilder
    private func composerArea(_ composer: Centraid_Core_V1_RoomChatComposer) -> some View {
        if voiceFailed, !composer.voiceError.isEmpty {
            Text(composer.voiceError).kitScaledFont(13).foregroundStyle(StateColor.red.text).padding(.horizontal, 8)
        }
        if !composer.error.isEmpty {
            Text(composer.error).kitScaledFont(13).foregroundStyle(StateColor.red.text).padding(.horizontal, 8)
                .accessibilityIdentifier("chat-error")
        }
        if !composer.attachments.isEmpty {
            HStack(spacing: 6) {
                ForEach(Array(composer.attachments.enumerated()), id: \.offset) { _, chip in
                    RoomChipView(chip: chip, onTap: onTap)
                }
            }
        }
        if voice {
            ChatVoiceBar(composer: composer, dictation: dictation) {
                if composer.streaming { onTap(composer.stopSelectorID) }
                endVoice()
            }
        } else {
            let edit: @MainActor (String) -> Void = { next in
                guard next != draft else { return }
                draft = next
                callbacks.change(composer.textSelectorID, sync.nextSeq(), .text(next))
            }
            ChatComposerView(
                text: Binding(get: { draft }, set: { edit($0) }),
                words: .init(
                    placeholder: composer.placeholder,
                    attach: composer.attachLabel,
                    voice: composer.voiceLabel,
                    send: composer.sendLabel,
                    stop: composer.stopLabel,
                    dictate: composer.dictateLabel,
                    cancelDictation: composer.dictateCancelLabel,
                    acceptDictation: composer.dictateAcceptLabel
                ),
                enabled: composer.enabled,
                hasAttachment: !composer.attachments.isEmpty,
                streaming: composer.streaming,
                plus: ChatPlusItem.items(
                    attachSelectorID: composer.attachSelectorID,
                    voiceAvailable: ChatDictation.canRecognise && !composer.voiceLabel.isEmpty && draft.isEmpty
                        && !composer.streaming && composer.attachments.isEmpty && !pending && composer.enabled
                ),
                dictation: dictation,
                onSend: {
                    onTap(composer.sendSelectorID)
                    draft = ChatDraft.afterSend(draft: draft, streaming: composer.streaming)
                },
                onStop: { if !composer.stopSelectorID.isEmpty { onTap(composer.stopSelectorID) } },
                onPhoto: { onTap(composer.attachSelectorID) },
                onVoice: {
                    reader.stop()
                    voice = true
                    voiceFailed = false
                    listen()
                },
                onDictate: ChatDictation.canRecognise ? {
                    voiceFailed = false
                    dictation.start(onText: { _ in }, onFailure: { voiceFailed = true })
                } : nil,
                onCancelDictation: { dictation.stop() },
                onAcceptDictation: {
                    let said = dictation.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                    dictation.stop()
                    if !said.isEmpty { edit(draft.isEmpty ? said : draft + " " + said) }
                }
            )
        }
    }

    // MARK: voice chat

    private func endVoice(failed: Bool = false) {
        session += 1
        voice = false
        waiting = false
        voiceFailed = failed
        dictation.stop()
        reader.stop()
    }

    private func listen() {
        let ticket = session
        previousAnswer = thread.messages.last?.key
        dictation.start(onText: { _ in }, onFinal: { text in
            guard voice, session == ticket else { return }
            guard phase == .active else { endVoice(); return }
            guard let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  text.unicodeScalars.count <= 4000, draft.isEmpty else {
                endVoice(failed: true)
                return
            }
            waiting = true
            draft = text
            callbacks.change(thread.composer.textSelectorID, sync.nextSeq(), .text(text))
            onTap(thread.composer.sendSelectorID)
        })
    }

    private func speakAnswer() {
        guard voice, waiting, let last = thread.messages.last,
              last.key != previousAnswer, !last.mine, !last.streaming else { return }
        waiting = false
        guard !last.hasChange, !last.hasEnded, !last.text.isEmpty else {
            endVoice()
            return
        }
        let ticket = session
        reader.toggle(last) { spoken in
            guard voice, session == ticket else { return }
            if spoken && phase == .active && draft.isEmpty { listen() } else { endVoice(failed: !spoken) }
        }
    }

    private func adoptDraft(_ remote: String) {
        if sync.shouldAdopt(remoteValue: remote, acceptedSeq: thread.composer.draft.acceptedSeq, localText: draft) {
            draft = remote
        }
    }
}

private final class ChatLayoutBox {
    var edge: CGFloat = 0
    var viewport: CGFloat = 0
    var top: CGFloat = 0
    /// The reader is on a question just sent: a growing answer leaves it in place until Latest is tapped.
    var held = false

    var topAnchor: UnitPoint { UnitPoint(x: 0.5, y: viewport > 0 ? top / viewport : 0) }
}

/// Where the last message's own words end, without the room left under them for an answer.
private struct ChatTextEndKey: PreferenceKey {
    static let defaultValue: CGFloat = .infinity
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = min(value, nextValue()) }
}

/// Voice chat's listening state in the composer's place: the level, what was heard so far and the way out.
private struct ChatVoiceBar: View {
    let composer: Centraid_Core_V1_RoomChatComposer
    let dictation: ChatDictation
    let onEnd: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if dictation.listening {
                Text(dictation.transcript.isEmpty ? composer.listeningLabel : dictation.transcript)
                    .kitScaledFont(15)
                    .foregroundStyle(dictation.transcript.isEmpty ? Surface.meta : Surface.ink)
                    .lineLimit(3)
                    .padding(.horizontal, 8)
            }
            Button(action: onEnd) {
                Text(composer.endVoiceLabel)
                    .kitScaledFont(15, weight: .semibold)
                    .foregroundStyle(AppAccent("").onFill)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(Capsule().fill(AppAccent("").fill))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("chat-voice")
        }
    }
}

private struct ChatSelectTextSheet: View {
    let text: String

    var body: some View {
        ScrollView {
            Text(text)
                .kitScaledFont(17)
                .lineSpacing(5)
                .foregroundStyle(Surface.ink)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(20)
        }
        .background(Surface.sheet.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

enum ChatShare {
    @MainActor
    static func present(_ text: String) {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
        var controller = scene?.windows.first(where: \.isKeyWindow)?.rootViewController
        while let next = controller?.presentedViewController { controller = next }
        guard let controller else { return }
        let sheet = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        sheet.popoverPresentationController?.sourceView = controller.view
        controller.present(sheet, animated: true)
    }
}
