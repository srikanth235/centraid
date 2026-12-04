import Foundation

@MainActor
final class StageCursor {
    enum Step {
        case paused(UInt64)
        case finished(Centraid_Core_V1_StageHandle, UInt64)
        case refused
    }

    nonisolated static let chunkBytes: UInt64 = 4 * 1024 * 1024
    nonisolated static let sliceBytes = 256 * 1024

    private let core: any ScreenCore
    private let owner: String
    private let stagingID: String
    private let sliceLimit: Int
    private let read: @MainActor (Int) async throws -> Data
    private let closeSource: @MainActor () -> Void
    private let current: @MainActor () -> Bool
    private let yieldStage: @MainActor (String) async -> Bool
    private var offset: UInt64
    private var sequence: UInt64 = 0
    private var closed = false
    private var readerClosed = false

    private init(
        core: any ScreenCore,
        begin: StageDoor.Begin,
        begun: Centraid_Core_V1_StageBegun,
        read: @escaping @MainActor (Int) async throws -> Data,
        closeSource: @escaping @MainActor () -> Void,
        current: @escaping @MainActor () -> Bool,
        yieldStage: @escaping @MainActor (String) async -> Bool
    ) {
        self.core = core
        owner = begin.ownerVaultID
        stagingID = begun.stagingID
        sliceLimit = min(max(Int(begun.chunkBytes), 1), Self.sliceBytes)
        offset = begun.resumeOffset
        self.read = read
        self.closeSource = closeSource
        self.current = current
        self.yieldStage = yieldStage
    }

    static func open(
        core: any ScreenCore,
        begin: StageDoor.Begin,
        read: @escaping @MainActor (Int) async throws -> Data,
        closeSource: @escaping @MainActor () -> Void,
        current: @escaping @MainActor () -> Bool = { true },
        yieldStage: @escaping @MainActor (String) async -> Bool
    ) async -> StageCursor? {
        let response = await StageDoor.send(core, owner: begin.ownerVaultID, .begin(StageDoor.frame(begin)))
        guard case let .success(.begun(begun)?) = response else {
            closeSource()
            return nil
        }
        guard begun.resumeOffset == 0 else {
            closeSource()
            await StageDoor.abort(core, begun.stagingID, owner: begin.ownerVaultID)
            return nil
        }
        return StageCursor(core: core, begin: begin, begun: begun, read: read,
            closeSource: closeSource, current: current, yieldStage: yieldStage)
    }

    func advance(quantumBytes: UInt64) async -> Step {
        guard !closed else { return .refused }
        guard quantumBytes == 0 || quantumBytes % Self.chunkBytes == 0, current() else {
            await close()
            return .refused
        }
        var progressed: UInt64 = 0
        do {
            while !closed {
                try Task.checkCancellation()
                if quantumBytes > 0, progressed >= quantumBytes {
                    guard offset % Self.chunkBytes == 0, await yieldStage(stagingID) else {
                        await close()
                        return .refused
                    }
                    return .paused(progressed)
                }
                let limit = quantumBytes == 0 ? sliceLimit : Int(min(UInt64(sliceLimit), quantumBytes - progressed))
                let slice = try await read(limit)
                try Task.checkCancellation()
                guard slice.count <= limit else { throw CocoaError(.fileReadUnknown) }
                if slice.isEmpty { return await finish(progressed) }
                let chunk = Centraid_Core_V1_StageChunk.with {
                    $0.stagingID = stagingID
                    $0.seq = sequence
                    $0.payload = slice
                }
                let response = await StageDoor.send(core, owner: owner, .chunk(chunk))
                guard case .success(.chunked?) = response else {
                    await close()
                    return .refused
                }
                sequence += 1
                offset += UInt64(slice.count)
                progressed += UInt64(slice.count)
            }
        } catch {
            await close()
        }
        return .refused
    }

    func isValid() async -> Bool {
        guard !closed else { return false }
        let valid = await StageDoor.pause(core, owner: owner, stagingID: stagingID)
        if !valid { await close() }
        return valid
    }

    func closeReader() {
        guard !readerClosed else { return }
        readerClosed = true
        closeSource()
    }

    func close() async {
        guard !closed else { return }
        closed = true
        closeReader()
        await StageDoor.abort(core, stagingID, owner: owner)
    }

    private func finish(_ progressed: UInt64) async -> Step {
        guard current() else {
            await close()
            return .refused
        }
        let end = Centraid_Core_V1_StageEnd.with { $0.stagingID = stagingID }
        let response = await StageDoor.send(core, owner: owner, .end(end))
        guard !Task.isCancelled, case let .success(.handle(handle)?) = response else {
            await close()
            return .refused
        }
        closed = true
        closeReader()
        return .finished(handle, progressed)
    }
}
