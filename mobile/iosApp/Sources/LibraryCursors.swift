import Foundation

@MainActor
final class LibraryCursors {
    struct Key: Hashable {
        let owner: String
        let source: String
        let version: String
        let role: String
    }

    private var readers: [Key: StageCursor] = [:]
    private var advancing = false
    private var generation: UInt64 = 0
    private var openingKey: Key?
    private var openingReader: (@MainActor () -> Void)?

    var retainedCount: Int { readers.count }

    func opening(_ close: (@MainActor () -> Void)?) { openingReader = close }

    func advance(
        lane: UInt32,
        key: Key,
        quantumBytes: UInt64,
        open: @MainActor () async -> StageCursor?
    ) async -> StageCursor.Step {
        guard (0...2).contains(lane), quantumBytes > 0,
              quantumBytes % StageCursor.chunkBytes == 0, !advancing else { return .refused }
        advancing = true
        let currentGeneration = generation
        defer { advancing = false }
        for (prior, cursor) in Array(readers) {
            if !(await cursor.isValid()) { readers.removeValue(forKey: prior) }
        }
        let stale = readers.keys.filter { $0.owner == key.owner && $0.source == key.source && $0.version != key.version }
        for prior in stale {
            if let cursor = readers.removeValue(forKey: prior) { await cursor.close() }
        }
        guard generation == currentGeneration else { return .refused }
        var cursor = readers[key]
        if cursor == nil {
            guard readers.count < 3 else { return .refused }
            openingKey = key
            let result = await open()
            openingKey = nil
            guard let opened = result else { return .refused }
            guard generation == currentGeneration else {
                await opened.close()
                return .refused
            }
            cursor = opened
            readers[key] = opened
        }
        guard let cursor else { return .refused }
        let step = await cursor.advance(quantumBytes: quantumBytes)
        if case .paused = step {} else { readers.removeValue(forKey: key) }
        return step
    }

    static func key(owner: String, source: String, ref: String, version: String, role: String, expectedHash: String) -> Key {
        Key(owner: owner, source: source.isEmpty ? "os:\(expectedHash):\(ref)" : source, version: version, role: role)
    }

    func invalidate(_ key: Key, allRoles: Bool) async {
        func matches(_ other: Key) -> Bool {
            other.owner == key.owner && other.source == key.source && other.version == key.version
                && (allRoles || other.role == key.role)
        }
        if let openingKey, matches(openingKey) {
            generation += 1
            openingReader?()
            openingReader = nil
        }
        let failed = readers.keys.filter(matches)
        for prior in failed {
            if let cursor = readers.removeValue(forKey: prior) { await cursor.close() }
        }
    }

    func close() async {
        generation += 1
        openingReader?()
        openingReader = nil
        let prior = Array(readers.values)
        readers.removeAll()
        for cursor in prior { cursor.closeReader() }
        for cursor in prior { await cursor.close() }
    }
}
