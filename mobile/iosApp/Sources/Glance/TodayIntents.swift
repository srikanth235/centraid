import AppIntents
import Foundation

extension WhatsNextIntent {
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let spoken = Self.answer(for: TodayGlanceSnapshot.load(), now: Date())
        return .result(dialog: IntentDialog(stringLiteral: spoken))
    }

    static func answer(for snapshot: TodayGlanceSnapshot?, now: Date) -> String {
        guard let snapshot else { return KitWords.OPEN_DAY_PROMPT }
        if snapshot.isStale(now: now) {
            guard let stale = snapshot.staleSentence, !stale.isEmpty else { return KitWords.OPEN_DAY_PROMPT }
            return stale
        }
        if let next = snapshot.next(now: now) { return next.text }
        let empty = snapshot.lines.isEmpty ? snapshot.summary : snapshot.nothingElse
        guard let empty, !empty.isEmpty else { return KitWords.OPEN_DAY_PROMPT }
        return empty
    }
}
