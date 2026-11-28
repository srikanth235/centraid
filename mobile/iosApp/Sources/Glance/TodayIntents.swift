import AppIntents
import Foundation

struct WhatsNextIntent: AppIntent {
    static let title: LocalizedStringResource = KitWords.WHATS_NEXT_INTENT_TITLE
    static let openAppWhenRun: Bool = false

    init() {}

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let spoken: String
        if let snapshot = TodayGlanceSnapshot.load() {
            if let first = snapshot.lines.first {
                spoken = first.text
            } else if !snapshot.summary.isEmpty {
                spoken = snapshot.summary
            } else {
                spoken = KitWords.OPEN_DAY_PROMPT
            }
        } else {
            spoken = KitWords.OPEN_DAY_PROMPT
        }
        return .result(dialog: IntentDialog(stringLiteral: spoken))
    }
}
