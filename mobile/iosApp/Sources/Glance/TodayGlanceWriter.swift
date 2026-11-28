import Foundation
import WidgetKit

enum TodayGlanceWriter {
    enum Failure: Error, CustomStringConvertible {
        case noContainer
        case write(String)

        var description: String {
            switch self {
            case .noContainer: return "the App Group container is not available"
            case let .write(reason): return "the snapshot could not be written: \(reason)"
            }
        }
    }

    static func keep(
        _ document: Data,
        in directory: URL? = TodayGlanceSnapshot.containerURL(),
        reload: () -> Void = { WidgetCenter.shared.reloadAllTimelines() }
    ) throws {
        guard let directory else { throw Failure.noContainer }
        var file = directory.appendingPathComponent(TodayGlanceSnapshot.fileName)
        do {
            try document.write(
                to: file,
                options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
            )
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try file.setResourceValues(values)
        } catch {
            throw Failure.write(String(describing: error))
        }
        reload()
    }

    static func clear() {
        guard let url = TodayGlanceSnapshot.containerURL()?.appendingPathComponent(TodayGlanceSnapshot.fileName) else { return }
        try? FileManager.default.removeItem(at: url)
        WidgetCenter.shared.reloadAllTimelines()
    }

}
