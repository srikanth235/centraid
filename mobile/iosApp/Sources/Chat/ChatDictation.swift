import AVFoundation
import Observation
import Speech
import os

// Each tap owns one speech request. Only this lock permits appends and the single endAudio call.
// The engine's borrowed buffer stays on the callback thread for the duration of append.
private struct DictationInput: Sendable {
    private let live: OSAllocatedUnfairLock<SFSpeechAudioBufferRecognitionRequest?>

    init(_ request: SFSpeechAudioBufferRecognitionRequest) {
        live = OSAllocatedUnfairLock(uncheckedState: request)
    }

    func append(_ buffer: AVAudioPCMBuffer) {
        live.withLockUnchecked { $0?.append(buffer) }
    }

    func finish() {
        live.withLock { request in
            request?.endAudio()
            request = nil
        }
    }
}

/// Chat's dictation (`ChatDictation`): the phone's own speech recognition, into the draft. On-device
/// recognition is required, never preferred: a question about the vault never leaves the phone, so
/// a phone that cannot recognise offline does not dictate at all.
@MainActor
@Observable
final class ChatDictation {
    private(set) var listening = false
    private(set) var startedAt: Date?
    private(set) var transcript = ""
    /// 0 to 1, the microphone's level for the bars.
    private(set) var level: Float = 0

    @ObservationIgnored private var engine: AVAudioEngine?
    @ObservationIgnored private var audio: DictationInput?
    @ObservationIgnored private var task: SFSpeechRecognitionTask?

    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var silence: Task<Void, Never>?

    /// Whether speech can be turned into text on this phone. A recogniser that is only busy for now still
    /// offers the mic, and a start that fails says so.
    static let canRecognise = (SFSpeechRecognizer(locale: .current) ?? SFSpeechRecognizer())?.supportsOnDeviceRecognition == true

    @ObservationIgnored private let authorize: @Sendable () async -> Bool

    init(authorize: @escaping @Sendable () async -> Bool = ChatDictation.authorized) {
        self.authorize = authorize
    }

    func start(
        onText: @escaping @MainActor (String) -> Void,
        onFinal: (@MainActor (String?) -> Void)? = nil,
        onFailure: (@MainActor () -> Void)? = nil
    ) {
        guard !listening else { return }
        generation += 1
        let token = generation
        let authorize = authorize
        Task {
            guard await authorize(),
                  let recognizer = SFSpeechRecognizer(locale: .current) ?? SFSpeechRecognizer(),
                  recognizer.supportsOnDeviceRecognition, recognizer.isAvailable
            else {
                if token == generation {
                    onFinal?(nil)
                    onFailure?()
                }
                return
            }
            guard token == generation else { return }
            begin(recognizer, onText: onText, onFinal: onFinal, onFailure: onFailure)
        }
    }

    func stop() {
        generation += 1
        silence?.cancel()
        silence = nil
        guard listening else { return }
        engine?.stop()
        engine?.inputNode.removeTap(onBus: 0)
        audio?.finish()
        task?.cancel()
        engine = nil
        audio = nil
        task = nil
        listening = false
        startedAt = nil
        level = 0
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func begin(_ recognizer: SFSpeechRecognizer, onText: @escaping @MainActor (String) -> Void, onFinal: (@MainActor (String?) -> Void)?, onFailure: (@MainActor () -> Void)?) {
        let token = generation
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(.record, mode: .measurement, options: .duckOthers)
            try session.setActive(true, options: .notifyOthersOnDeactivation)
        } catch {
            onFinal?(nil)
            onFailure?()
            return
        }
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
            onFinal?(nil)
            onFailure?()
            return
        }
        let tapped = DictationInput(request)
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { @Sendable [weak self] buffer, _ in
            tapped.append(buffer)
            let level = Self.level(of: buffer)
            Task { @MainActor [weak self] in
                if self?.generation == token { self?.level = level }
            }
        }
        engine.prepare()
        do { try engine.start() } catch {
            input.removeTap(onBus: 0)
            tapped.finish()
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
            onFinal?(nil)
            onFailure?()
            return
        }
        self.engine = engine
        audio = tapped
        transcript = ""
        startedAt = Date()
        listening = true
        if let onFinal {
            silence = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(15))
                guard !Task.isCancelled, let self, self.generation == token else { return }
                self.stop()
                onFinal(nil)
            }
        }
        task = recognizer.recognitionTask(with: request) { @Sendable [weak self] result, error in
            let text = result?.bestTranscription.formattedString
            let failed = error != nil
            let done = failed || result?.isFinal == true
            Task { @MainActor [weak self] in
                guard let self, self.generation == token else { return }
                if let text {
                    self.transcript = text
                    onText(text)
                }
                if done {
                    self.stop()
                    onFinal?(failed ? nil : text)
                    if failed { onFailure?() }
                } else if onFinal != nil, text != nil {
                    self.silence?.cancel()
                    self.silence = Task { @MainActor [weak self] in
                        try? await Task.sleep(for: .milliseconds(1400))
                        guard !Task.isCancelled, let self, self.generation == token else { return }
                        self.engine?.pause()
                        self.audio?.finish()
                        try? await Task.sleep(for: .seconds(5))
                        guard !Task.isCancelled, self.generation == token else { return }
                        self.stop()
                        onFinal?(nil)
                    }
                }
            }
        }
    }

    private nonisolated static func level(of buffer: AVAudioPCMBuffer) -> Float {
        guard let samples = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return 0 }
        var sum: Float = 0
        for index in 0..<Int(buffer.frameLength) { sum += samples[index] * samples[index] }
        let rms = (sum / Float(buffer.frameLength)).squareRoot()
        return min(1, rms * 12)
    }

    /// The system calls back on its own queues: each callback is `@Sendable`, since one that inherits the
    /// main actor traps there.
    nonisolated static func authorized() async -> Bool {
        let speech = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { @Sendable status in continuation.resume(returning: status) }
        }
        guard speech == .authorized else { return false }
        return await AVAudioApplication.requestRecordPermission()
    }
}
