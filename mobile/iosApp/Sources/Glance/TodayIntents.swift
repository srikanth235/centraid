import AppIntents
import Foundation

extension WhatsNextIntent {
    func perform() async throws -> some IntentResult & ProvidesDialog {
        .result(dialog: IntentDialog(stringLiteral: Self.answer(from: WidgetBook.read(), now: Date())))
    }

    static func answer(from book: WidgetBook?, now: Date) -> String {
        book?.said(ReadyWidget.next, now: now) ?? KitWords.OPEN_DAY_PROMPT
    }
}
