import Foundation

struct TodayGlanceSnapshot: Codable, Equatable, Sendable {
    static let supportedVersion = 1
    static let deviceKey = "widget.today"
    static let fileName = "widget.today.json"
    static let appGroup = "group.dev.centraid"

    var v: Int
    var ownerVaultId: String?
    var title: String
    var day: String
    var summary: String
    var lines: [Line]
    var refreshAfterMs: Int64?
    var staleSentence: String?
    var nothingElse: String?
    var tomorrowLabel: String?
    var tomorrow: [Line]?
    var reminders: [Line]?
    var reminderCount: Int?
    var reminderSummary: String?
    var reminderOverdue: String?
    var reminderStarred: String?
    var quickAddUrl: String?

    var quickAdd: URL? {
        guard let quickAddUrl, let url = URL(string: quickAddUrl),
              let parsed = Self.parseOpenURL(url), parsed.kind == "task", parsed.id == "new",
              let ownerVaultId, !ownerVaultId.isEmpty,
              let owners = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.filter({ $0.name == "owner_vault_id" }),
              owners.count == 1, owners[0].value == ownerVaultId else { return nil }
        return url
    }

    struct Line: Codable, Equatable, Sendable, Identifiable {
        var text: String
        var url: String
        var kind: String
        var time: String?
        var allDay: Bool?
        var atMs: Int64?
        var place: String?

        var id: String { "\(kind):\(url):\(text)" }

        var startDate: Date? {
            atMs.map { Date(timeIntervalSince1970: Double($0) / 1_000) }
        }
    }

    /// Today's lines still ahead at `now`: all-day lines, and timed lines not yet started.
    func upcoming(now: Date) -> [Line] {
        guard !isStale(now: now) else { return [] }
        return lines.filter { line in
            line.allDay == true || (line.startDate.map { $0 > now } ?? true)
        }
    }

    /// What is up next at `now`: the next timed line, else the first all-day one.
    func next(now: Date) -> Line? {
        let ahead = upcoming(now: now)
        return ahead.first { $0.allDay != true } ?? ahead.first
    }

    static func decode(_ data: Data) -> TodayGlanceSnapshot? {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        guard let snapshot = try? decoder.decode(TodayGlanceSnapshot.self, from: data),
              snapshot.v == supportedVersion
        else { return nil }
        return snapshot
    }

    var refreshDate: Date? {
        refreshAfterMs.map { Date(timeIntervalSince1970: Double($0) / 1_000) }
    }

    func isStale(now: Date) -> Bool {
        guard let refreshDate else { return false }
        return now >= refreshDate
    }

    static func containerURL() -> URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)
    }

    static func load() -> TodayGlanceSnapshot? {
        guard let url = containerURL()?.appendingPathComponent(fileName),
              let data = try? Data(contentsOf: url)
        else { return nil }
        return decode(data)
    }

    static func parseOpenURL(_ url: URL) -> (kind: String, id: String)? {
        guard url.scheme == "centraid", url.host == "open" else { return nil }
        let parts = url.pathComponents.filter { $0 != "/" && !$0.isEmpty }
        guard parts.count == 2, !parts[0].isEmpty, !parts[1].isEmpty else { return nil }
        return (parts[0], parts[1])
    }
}
