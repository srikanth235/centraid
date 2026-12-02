import AppIntents
import Foundation

extension WhatsNextIntent {
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let spoken: String
        if let snapshot = TodayGlanceSnapshot.load() {
            if let first = snapshot.next(now: Date()) {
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
