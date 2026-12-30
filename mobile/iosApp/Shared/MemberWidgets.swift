import AppIntents
import Foundation
import WidgetKit

struct MemberCard: Codable, Equatable, Sendable {
    enum Drawing: Int, Codable {
        case say = 1, next, count, face, list, level, doses, ring, bars, touch, photo, paper, page, day, rows
    }

    enum Sky: Int, Codable { case none, sun, moon }

    enum DoseState: Int, Codable { case taken = 1, now, later, skipped, due }

    struct Action: Codable, Equatable {
        let text: String
        let icon: String
        let spoken: String
        let token: String
        let opensApp: Bool
    }

    struct Picture: Codable, Equatable {
        let key: String
        let initials: String
    }

    struct Row: Codable, Equatable {
        let text: String
        let detail: String
        let icon: String
        let picture: Picture?
        let main: Bool
        let spoken: String
        let open: String
        let button: Action?
    }

    struct Dots: Codable, Equatable {
        let lit: Int
        let total: Int
    }

    struct Dose: Codable, Equatable {
        let label: String
        let state: DoseState
    }

    struct Ribbon: Codable, Equatable {
        let events: [[Int]]
        let now: Int?
        let hours: [String]
    }

    let selection: String
    let size: Int
    let drawing: Drawing
    let ground: String
    let quiet: Bool
    let sky: Sky
    let label: String
    let answer: String
    let note: String
    /// The words after a name, which stay when the name is cut.
    let labelTail: String
    let labelUntil: Date?
    let answerUntil: Date?
    let heading: String
    let picture: Picture?
    let percent: Int
    let dots: Dots?
    let bars: [DayBar]
    let doses: [Dose]
    let ribbon: Ribbon?
    let rows: [Row]
    let more: String
    let spoken: String
    let open: String
    let button: Action?
    let refresh: [Int64]
    let from: Int64

    func accepts(_ token: String, opening: Bool) -> Bool {
        guard !token.isEmpty else { return false }
        if opening && (open == token || rows.contains(where: { $0.open == token })) { return true }
        return ([button] + rows.map(\.button)).compactMap { $0 }.contains {
            $0.token == token && $0.opensApp == opening
        }
    }

    var start: Date { Self.date(from) }

    /// When it stops being true and nothing follows it.
    var end: Date? { refresh.last.map(Self.date) }

    private static func date(_ ms: Int64) -> Date {
        let seconds = Double(ms) / 1000
        return Date(timeIntervalSince1970: seconds)
    }

    var pictures: [Picture] { ([picture] + rows.map(\.picture)).compactMap { $0 }.filter { !$0.key.isEmpty } }
}

/// The widgets that need no choice. The core knows what each one shows by its id.
enum ReadyWidget: String, CaseIterable {
    case today, reminders, health

    static let ids = ["health/small", "reminders/medium", "reminders/small", "today/large", "today/small"]
    /// What Siri answers to “What’s next”.
    static let next = "next"

    var kind: String { "org.centraid.widget." + rawValue }

    func id(_ family: WidgetFamily) -> String {
        switch family {
        case .systemMedium: rawValue + "/medium"
        case .systemLarge: rawValue + "/large"
        default: rawValue + "/small"
        }
    }
}

struct WidgetBook: Codable, Equatable, Sendable {
    static let kind = "org.centraid.widget.member"
    static let kinds = [kind] + ReadyWidget.allCases.map(\.kind)
    static let signal = "org.centraid.widgets.changed"
    static let file = "member-widgets.json"
    static let mostChosen = 32
    let owner: String
    let choices: [WidgetChoice]
    let cards: [MemberCard]
    var pictures: [String: Data] = [:]

    static func home() -> URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: "group.org.centraid")
    }

    static func read(in directory: URL? = home()) -> Self? {
        guard let url = directory?.appendingPathComponent(file),
              let data = try? Data(contentsOf: url),
              let book = try? JSONDecoder().decode(Self.self, from: data),
              !book.owner.isEmpty, Set(book.cards.map(\.selection)).count <= mostChosen + ReadyWidget.ids.count + 1,
              book.choices.allSatisfy({ $0.id.hasPrefix(book.owner + "/") }),
              book.cards.allSatisfy({ $0.selection.hasPrefix(book.owner + "/") })
        else { return nil }
        return book
    }

    /// The cards from `now` on, first the one that is true now.
    func ahead(_ selection: String, now: Date = Date()) -> [MemberCard] {
        let ms = Int64(now.timeIntervalSince1970 * 1000)
        let mine = cards.filter { $0.selection == selection }.sorted { $0.from < $1.from }
        let current = mine.lastIndex { $0.from <= ms } ?? 0
        return Array(mine.dropFirst(current))
    }

    func card(_ selection: String) -> MemberCard? {
        ahead(selection).first
    }

    /// The sentence that is true at `now`, or nil once the cards made ahead have run out.
    func said(_ id: String, now: Date) -> String? {
        let cards = ahead(owner + "/" + id, now: now)
        if let end = cards.last?.end, end <= now { return nil }
        return cards.first?.spoken
    }

    func part(_ kind: String) -> Self {
        let mine = cards.filter { card in
            let id = card.selection.dropFirst(owner.count + 1)
            let ready = ReadyWidget.allCases.first { id.hasPrefix($0.rawValue + "/") }
            return (ready?.kind ?? Self.kind) == kind
        }
        let keys = Set(mine.flatMap(\.pictures).map(\.key))
        return Self(
            owner: owner, choices: kind == Self.kind ? choices : [], cards: mine,
            pictures: pictures.filter { keys.contains($0.key) }
        )
    }

    func pictures(of card: MemberCard) -> [String: Data] {
        let keys = Set(card.pictures.map(\.key))
        return pictures.filter { keys.contains($0.key) }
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
