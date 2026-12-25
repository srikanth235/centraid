import Foundation

/// Which Keychain service the device store is on, recorded in a file of its own.
struct SecretGenerations: Sendable {
    let pointer: URL
    let base: String
    var publish: @Sendable (Data, URL) throws -> Void = { try $0.write(to: $1, options: .atomic) }

    static let app = SecretGenerations(
        pointer: URL.applicationSupportDirectory.appending(path: "secret-store-generation"),
        base: "centraid.v1."
    )

    func service() -> String? {
        active().map(service)
    }

    /// Moves to the next service, only once `usable` has shown that it works.
    func advance(if usable: (String) -> Bool) -> Bool {
        guard let current = active(), usable(service(current + 1)) else { return false }
        do {
            try FileManager.default.createDirectory(
                at: pointer.deletingLastPathComponent(), withIntermediateDirectories: true)
            try publish(Data(String(current + 1).utf8), pointer)
            return true
        } catch {
            return false
        }
    }

    private func service(_ generation: Int) -> String {
        generation == 0 ? base : "\(base)\(generation)."
    }

    private func active() -> Int? {
        do {
            return Int(String(decoding: try Data(contentsOf: pointer), as: UTF8.self))
        } catch CocoaError.fileReadNoSuchFile {
            return 0
        } catch {
            return nil
        }
    }
}
