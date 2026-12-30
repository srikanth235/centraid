import AppIntents
import Foundation
import WidgetKit

struct MemberCard: Codable, Equatable, Sendable {
    enum Style: Int, Codable { case list = 1, number, progress, countdown, text, photo, row }

    struct Action: Codable, Equatable {
        let text: String
        let spoken: String
        let token: String
        let opensApp: Bool
    }

    struct Line: Codable, Equatable {
        let style: Style
        let icon: String
        let text: String
        let detail: String
        let unit: String
        let spoken: String
        let percent: Int?
        let thumbnail: Data?
        let open: String
        let button: Action?
    }

    let selection: String
    let size: Int
    let title: String
    let subtitle: String
    let spoken: String
    let lines: [Line]
    let more: String
    let open: String
    let button: Action?
    let refresh: [Int64]

    func accepts(_ token: String, opening: Bool) -> Bool {
        guard !token.isEmpty else { return false }
        if opening && (open == token || lines.contains(where: { $0.open == token })) { return true }
        return ([button] + lines.map(\.button)).compactMap { $0 }.contains {
            $0.token == token && $0.opensApp == opening
        }
    }
}

struct WidgetBook: Codable, Equatable, Sendable {
    static let kind = "org.centraid.widget.member"
    static let signal = "org.centraid.widgets.changed"
    static let file = "member-widgets.json"
    let owner: String
    let choices: [WidgetChoice]
    let cards: [MemberCard]

    static func read(in directory: URL? = TodayGlanceSnapshot.containerURL()) -> Self? {
        guard let url = directory?.appendingPathComponent(file),
              let data = try? Data(contentsOf: url),
              let book = try? JSONDecoder().decode(Self.self, from: data),
              !book.owner.isEmpty, book.cards.count <= 32,
              book.choices.allSatisfy({ $0.id.hasPrefix(book.owner + "/") }),
              book.cards.allSatisfy({ $0.selection.hasPrefix(book.owner + "/") })
        else { return nil }
        return book
    }

    func card(_ selection: String) -> MemberCard? {
        cards.first { $0.selection == selection }
    }

    func boundary(after now: Date) -> Date? {
        cards.flatMap(\.refresh).map { Date(timeIntervalSince1970: Double($0) / 1000) }
            .filter { $0 > now }.min()
    }
}

struct WidgetChoice: Codable, Equatable {
    let id: String
    let title: String
    let size: Int
}

struct FamilyChoices: DynamicOptionsProvider {
    let size: Int
    func results() async throws -> IntentItemCollection<String> {
        let choices = WidgetBook.read()?.choices.filter { $0.size == size } ?? []
        return IntentItemCollection(sections: [
            IntentItemSection(items: choices.map { IntentItem($0.id, title: "\($0.title)") })
        ])
    }
}

struct ChooseMemberWidget: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Your widget"
    @Parameter(title: "Widget", optionsProvider: FamilyChoices(size: 1)) var small: String?
    @Parameter(title: "Widget", optionsProvider: FamilyChoices(size: 2)) var medium: String?
    @Parameter(title: "Widget", optionsProvider: FamilyChoices(size: 3)) var large: String?

    static var parameterSummary: some ParameterSummary {
        Switch(.widgetFamily) {
            Case(.systemSmall) { Summary { \.$small } }
            Case(.systemMedium) { Summary { \.$medium } }
            DefaultCase { Summary { \.$large } }
        }
    }

    func selection(_ family: WidgetFamily) -> String? {
        switch family {
        case .systemSmall: small
        case .systemMedium: medium
        case .systemLarge: large
        default: nil
        }
    }
}

struct OpenMemberWidget: AppIntent {
    static let title: LocalizedStringResource = "Open in Centraid"
    static let isDiscoverable = false
    static let openAppWhenRun = true
    @Parameter(title: "Widget") var selection: String
    @Parameter(title: "Item") var token: String

    init() {}
    init(_ selection: String, _ token: String) {
        self.selection = selection
        self.token = token
    }

    @MainActor func perform() async throws -> some IntentResult {
        #if !CENTRAID_WIDGET
        await WidgetSession.open(selection, token: token)
        #endif
        return .result()
    }
}

struct LoadMemberWidget: AppIntent {
    static let title: LocalizedStringResource = "Refresh your widget"
    static let isDiscoverable = false
    @available(iOS 26.0, *)
    static var supportedModes: IntentModes { [.background, .foreground(.dynamic)] }
    @Parameter(title: "Widget") var selection: String

    init() {}
    init(_ selection: String) { self.selection = selection }

    @MainActor func perform() async throws -> some IntentResult {
        #if !CENTRAID_WIDGET
        if !(await WidgetSession.load(selection)) {
            if #available(iOS 26.0, *) {
                try await continueInForeground(alwaysConfirm: false)
            } else {
                try await requestToContinueInForeground()
            }
            WidgetSession.changed()
        }
        #endif
        return .result()
    }
}

struct MemberButton: AppIntent {
    static let title: LocalizedStringResource = "Update your widget"
    static let isDiscoverable = false
    @available(iOS 26.0, *)
    static var supportedModes: IntentModes { [.background, .foreground(.dynamic)] }
    @Parameter(title: "Widget") var selection: String
    @Parameter(title: "Button") var token: String
    @Parameter(title: "Item") var item: String

    init() {}
    init(_ selection: String, _ token: String, item: String) {
        self.selection = selection
        self.token = token
        self.item = item
    }

    @MainActor func perform() async throws -> some IntentResult {
        #if !CENTRAID_WIDGET
        if !(await WidgetSession.press(selection, token: token)) {
            if #available(iOS 26.0, *) {
                try await continueInForeground(alwaysConfirm: false)
            } else {
                try await requestToContinueInForeground()
            }
            await WidgetSession.open(selection, token: item)
        }
        #endif
        return .result()
    }
}

#if !CENTRAID_WIDGET
extension LoadMemberWidget: ForegroundContinuableIntent {}
extension MemberButton: ForegroundContinuableIntent {}
#endif
