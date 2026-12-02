import AVFoundation
import Observation
import Speech

/// Chat's dictation (`ChatDictation`): the phone's own speech recognition, into the draft. On-device
/// recognition is required, never preferred: a question about the vault never leaves the phone, so
/// a phone that cannot recognise offline does not dictate at all.
@MainActor
@Observable
final class ChatDictation {
    private(set) var listening = false
    private(set) var transcript = ""
    /// 0 to 1, the microphone's level for the bars.
    private(set) var level: Float = 0

    @ObservationIgnored private var engine: AVAudioEngine?
    @ObservationIgnored private var request: SFSpeechAudioBufferRecognitionRequest?
    @ObservationIgnored private var task: SFSpeechRecognitionTask?

    func start(onText: @escaping @MainActor (String) -> Void) {
        guard !listening else { return }
        Task {
            guard await Self.authorized(),
                  let recognizer = SFSpeechRecognizer(locale: .current) ?? SFSpeechRecognizer(),
                  recognizer.supportsOnDeviceRecognition, recognizer.isAvailable
            else { return }
            begin(recognizer, onText: onText)
        }
    }

    func stop() {
        guard listening else { return }
        engine?.stop()
        engine?.inputNode.removeTap(onBus: 0)
        request?.endAudio()
        task?.finish()
        engine = nil
        request = nil
        task = nil
        listening = false
        level = 0
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func begin(_ recognizer: SFSpeechRecognizer, onText: @escaping @MainActor (String) -> Void) {
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(.record, mode: .measurement, options: .duckOthers)
            try session.setActive(true, options: .notifyOthersOnDeactivation)
        } catch { return }
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            request.append(buffer)
            let level = Self.level(of: buffer)
            Task { @MainActor [weak self] in self?.level = level }
        }
        engine.prepare()
        do { try engine.start() } catch { return }
        self.engine = engine
        self.request = request
        transcript = ""
        listening = true
        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            let text = result?.bestTranscription.formattedString
            let done = error != nil || result?.isFinal == true
            Task { @MainActor [weak self] in
                guard let self else { return }
                if let text {
                    self.transcript = text
                    onText(text)
                }
                if done { self.stop() }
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

    private static func authorized() async -> Bool {
        let speech = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
        }
        guard speech == .authorized else { return false }
        return await AVAudioApplication.requestRecordPermission()
    }
}
