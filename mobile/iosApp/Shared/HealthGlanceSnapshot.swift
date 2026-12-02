import Foundation

/// The Rust-owned Health widget document stored under `widget.health`.
/// Compiled into both the app and widget extension; it only decodes the snapshot.
struct HealthGlanceSnapshot: Codable, Equatable, Sendable {
    static let supportedVersion = 1
    static let fileName = "health-glance.json"
    static let widgetKind = "dev.centraid.widget.health"
    static let deviceKey = "widget.health"
    static let appGroup = TodayGlanceSnapshot.appGroup

    var v: Int
    var ownerVaultId: String?
    var title: String
    var day: String
    var summary: String
    var metrics: [Metric]
    var lines: [Line]
    var open: String?
    var refreshAfterMs: Int64?
    var staleTitle: String?
    var staleSentence: String?
    var stepsCaption: String?
    var sleepLine: String?

    struct Metric: Codable, Equatable, Sendable, Identifiable {
        var metric: String
        var value: Double
        var unit: String
        var label: String
        var name: String?
        var figure: String?
        var figureUnit: String?
        var id: String { metric }
    }

    struct Line: Codable, Equatable, Sendable, Identifiable {
        var text: String
        var url: String
        var kind: String
        var id: String { "\(kind):\(url):\(text)" }
    }

    static func decode(_ data: Data) -> HealthGlanceSnapshot? {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        guard let snapshot = try? decoder.decode(HealthGlanceSnapshot.self, from: data),
              snapshot.v == supportedVersion
        else { return nil }
        return snapshot
    }

    static func containerURL() -> URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)
    }

    static func load() -> HealthGlanceSnapshot? {
        guard let url = containerURL()?.appendingPathComponent(fileName),
              let data = try? Data(contentsOf: url)
        else { return nil }
        return decode(data)
    }

    var refreshDate: Date? {
        refreshAfterMs.map { Date(timeIntervalSince1970: Double($0) / 1_000) }
    }

    func isStale(now: Date) -> Bool {
        guard let refreshDate else { return false }
        return now >= refreshDate
    }

    static func appURL(_ value: String?) -> URL? {
        guard let value, let url = URL(string: value), url.scheme == "centraid", url.host == "open" else {
            return nil
        }
        return url
    }
}
