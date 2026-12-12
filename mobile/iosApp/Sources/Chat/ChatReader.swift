import AVFoundation
import Observation

@MainActor
@Observable
final class ChatReader: NSObject, AVSpeechSynthesizerDelegate {
    private let speaker = AVSpeechSynthesizer()
    private var active: AVSpeechUtterance?
    private var completion: (@MainActor (Bool) -> Void)?
    private(set) var key: String?

    override init() {
        super.init()
        speaker.delegate = self
    }

    func toggle(_ message: Centraid_Core_V1_RoomChatMessage, completion: (@MainActor (Bool) -> Void)? = nil) {
        let wasReading = key == message.key
        stop()
        guard !wasReading else { completion?(false); return }
        do {
            try AVAudioSession.sharedInstance().setCategory(.playback, mode: .spokenAudio)
        } catch {
            completion?(false)
            return
        }
        self.completion = completion
        let utterance = AVSpeechUtterance(string: message.text)
        key = message.key
        active = utterance
        speaker.speak(utterance)
    }

    func stop() {
        key = nil
        active = nil
        speaker.stopSpeaking(at: .immediate)
        let callback = completion
        completion = nil
        callback?(false)
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        finished(ObjectIdentifier(utterance), success: true)
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        finished(ObjectIdentifier(utterance), success: false)
    }

    private nonisolated func finished(_ id: ObjectIdentifier, success: Bool) {
        Task { @MainActor [weak self] in
            guard let self, let current = self.active, ObjectIdentifier(current) == id else { return }
            self.active = nil
            self.key = nil
            let callback = self.completion
            self.completion = nil
            callback?(success)
        }
    }
}
