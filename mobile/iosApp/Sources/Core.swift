import CentraidCoreC
import Foundation
import SwiftProtobuf
import os

/// One request at a time, in the order sent, on a thread with the 2 MiB stack that Rust gives its
/// own threads and its tests. A dispatch worker has 512 KiB, which a page that reads what it is
/// linked to can use up.
final class CoreLane: @unchecked Sendable {
    static let stackBytes = 2 << 20

    private let turn = NSCondition()
    private var waiting: [@Sendable () -> Void] = []
    private var stopped = false

    init(_ name: String) {
        let thread = Thread { [self] in
            while let work = next() { autoreleasepool(invoking: work) }
        }
        thread.name = name
        thread.stackSize = Self.stackBytes
        thread.qualityOfService = .userInitiated
        thread.start()
    }

    func async(_ work: @escaping @Sendable () -> Void) {
        turn.withLock { waiting.append(work) }
        turn.signal()
    }

    /// The work already sent still runs; then the thread ends.
    func stop() {
        turn.withLock { stopped = true }
        turn.signal()
    }

    private func next() -> (@Sendable () -> Void)? {
        turn.withLock {
            while waiting.isEmpty && !stopped { turn.wait() }
            return waiting.isEmpty ? nil : waiting.removeFirst()
        }
    }
}

/// THE SWIFT SIDE OF THE C ABI (#1135, lane C2): `centraid_open`, `centraid_call`,
/// `centraid_next_event`, `centraid_free` and `centraid_close`, wrapped once.
///
/// This is the whole of what Swift knows about the core. Every decision a
/// person sees is made in Rust (`crates/screens`): this actor sends a request,
/// hands back the answer, and streams the core events the shell consumes.
/// It holds no screen state, writes no copy and names no screen.
///
/// `CONTRACT.md`'s clauses, kept here: buffers are copied out and released only
/// through `centraid_free` (clause 1); `centraid_call` and `centraid_next_event`
/// run off the main thread (the core asserts the UI thread by name in debug); a
/// panic arrives as `CENTRAID_PANICKED` and the handle is not reused (clause 9).
actor Core {
    /// What can go wrong, as a value. `refused` carries the core's typed error;
    /// the member-facing sentence is the core's, never made up here.
    enum Failure: Error {
        case closed
        case poisoned(diagnosticID: String, sentence: String)
        case malformed(String)
        /// `centraid_open` answered `CENTRAID_VAULT_DAMAGED`: the vault file is untouched and no
        /// handle exists. The shell draws the launch screen for it (`VaultDamagedView`).
        case vaultDamaged
        case refused(Centraid_Core_V1_Error)
    }

    /// `centraid_open`'s JSON configuration (`crates/core-ffi/src/lib.rs`): the
    /// DIRECTORY the phone's vaults live in, never a vault (`{"shelf": dir}`,
    /// `CoreConfig::fronting`). The core opened over it holds no vault of its
    /// own; the Rust shelf opens every vault under it, keys each from the phone's
    /// secrets and sends every call about a vault to the one in front. A debug
    /// build's demo seed is the only secret in it and is never logged.
    struct Configuration: Encodable, Sendable {
        var shelf: String
        var devSeed: String?
        /// The folder of the sealed copy the fill extension reads. Without one the core keeps no copy.
        var fillFolder: String?
        var uiThreadName = "main"
        var expectedIdentity: String?
        /// Sent only after an open answered `VAULT_DAMAGED`: the core opens the same shelf without
        /// reading the damaged file so the Rust restore entry can run. Older cores ignore it; nil is
        /// left out of the JSON.
        var restoreDamaged: Bool?
    }

    /// The handle pointer, carried across queues. The core serialises its own
    /// calls and a handle is safe to share between `call` and `next_event`.
    private struct Raw: @unchecked Sendable {
        let pointer: OpaquePointer
    }

    private let raw: Raw
    /// THE SCREEN RUNTIME'S LANE: one request at a time, in the order sent, so a
    /// push is never overtaken by the event it opened the screen for.
    private let calls = CoreLane("org.centraid.core.call")
    /// THE BYTES' LANE: a stage streams a photograph or a document in many
    /// calls, and none of them may hold a tap behind it. The core serialises
    /// what must be serial itself.
    private let bulk = CoreLane("org.centraid.core.bulk")
    private var closed = false
    private let pendingCalls = DispatchGroup()
    private let stoppingPump = OSAllocatedUnfairLock(initialState: false)

    /// Which lane a call waits on.
    enum Lane {
        case screens
        case bulk
    }

    nonisolated let updates: AsyncStream<Centraid_Core_V1_ScreenUpdate>
    private nonisolated let updateSink: AsyncStream<Centraid_Core_V1_ScreenUpdate>.Continuation
    nonisolated let roomUpdates: AsyncStream<Centraid_Core_V1_RoomShown>
    private nonisolated let roomSink: AsyncStream<Centraid_Core_V1_RoomShown>.Continuation
    nonisolated let effects: AsyncStream<Centraid_Core_V1_ShellEffect>
    private nonisolated let effectSink: AsyncStream<Centraid_Core_V1_ShellEffect>.Continuation
    nonisolated let changes: AsyncStream<Centraid_Core_V1_ChangeEvent>
    private nonisolated let changeSink: AsyncStream<Centraid_Core_V1_ChangeEvent>.Continuation
    nonisolated let notifyUpdates: AsyncStream<Centraid_Core_V1_ScheduleNotifications>
    private nonisolated let notifySink: AsyncStream<Centraid_Core_V1_ScheduleNotifications>.Continuation
    nonisolated let restoreBytes: AsyncStream<Centraid_Core_V1_RestoreBytes>
    private nonisolated let restoreSink: AsyncStream<Centraid_Core_V1_RestoreBytes>.Continuation

    private init(raw: Raw) {
        self.raw = raw
        let stream = AsyncStream<Centraid_Core_V1_ScreenUpdate>.makeStream()
        updates = stream.stream
        updateSink = stream.continuation
        let rooms = AsyncStream<Centraid_Core_V1_RoomShown>.makeStream()
        roomUpdates = rooms.stream
        roomSink = rooms.continuation
        let shellEffects = AsyncStream<Centraid_Core_V1_ShellEffect>.makeStream()
        effects = shellEffects.stream
        effectSink = shellEffects.continuation
        let changes = AsyncStream<Centraid_Core_V1_ChangeEvent>.makeStream()
        self.changes = changes.stream
        changeSink = changes.continuation
        let notify = AsyncStream<Centraid_Core_V1_ScheduleNotifications>.makeStream()
        notifyUpdates = notify.stream
        notifySink = notify.continuation
        let restore = AsyncStream<Centraid_Core_V1_RestoreBytes>.makeStream()
        restoreBytes = restore.stream
        restoreSink = restore.continuation
    }

    deinit {
        calls.stop()
        bulk.stop()
    }

    /// Open the front core over the vault directory. Blocking: call from a
    /// background task (the core asserts it is not on the UI thread).
    static func open(_ configuration: Configuration) throws -> Core {
        let json = try JSONEncoder().encode(configuration)
        var handle: OpaquePointer?
        let status = json.withUnsafeBytes { bytes in
            centraid_open(
                bytes.bindMemory(to: UInt8.self).baseAddress, json.count, &handle)
        }
        if status == CENTRAID_VAULT_DAMAGED { throw Failure.vaultDamaged }
        guard status == CENTRAID_OK, let handle else {
            throw Failure.malformed("centraid_open answered \(status)")
        }
        let core = Core(raw: Raw(pointer: handle))
        core.startPump()
        return core
    }

    /// One request, one answer, off the caller's thread.
    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        try await call(request, lane: .screens)
    }

    /// One request on `lane`.
    func call(_ request: Centraid_Core_V1_Request, lane: Lane) async throws -> Centraid_Core_V1_Response {
        guard !closed else { throw Failure.closed }
        var envelope = Centraid_Core_V1_Envelope()
        envelope.body = .request(request)
        let bytes = try envelope.serializedData()
        let raw = self.raw
        let queue = lane == .bulk ? bulk : calls
        let pending = pendingCalls
        pending.enter()
        return try await withCheckedThrowingContinuation { continuation in
            queue.async {
                defer { pending.leave() }
                continuation.resume(with: Result { try Core.callSync(raw, bytes) })
            }
        }
    }

    /// Stop the bounded event pump and drain queued calls, then close the core.
    func close() async {
        guard !closed else { return }
        closed = true
        stoppingPump.withLock { $0 = true }
        let raw = self.raw
        // Actor reentrancy lets close arrive while a queued call is awaiting
        // its answer. Wait for both lanes and the event pump before releasing
        // the C handle. The pump checks stopping between bounded polls: close
        // cannot free its pointer in the gap before the next event call.
        // Keep the blocking close off the actor executor/UI thread.
        await withCheckedContinuation { continuation in
            pendingCalls.notify(queue: .global()) { [calls] in
                calls.async {
                    _ = centraid_close(raw.pointer)
                    continuation.resume()
                }
            }
        }
    }

    // MARK: - the five symbols

    private static func callSync(_ raw: Raw, _ request: Data) throws -> Centraid_Core_V1_Response {
        var out: UnsafeMutablePointer<UInt8>?
        var outLength = 0
        let status = request.withUnsafeBytes { bytes in
            centraid_call(
                raw.pointer, bytes.bindMemory(to: UInt8.self).baseAddress, request.count,
                &out, &outLength)
        }
        // Copy, then free through the core's own allocator and never `free(3)`.
        let answer = out.map { Data(bytes: $0, count: outLength) }
        if let out { centraid_free(out, outLength) }
        let envelope = try answer.map { try Centraid_Core_V1_Envelope(serializedBytes: $0) }
        if case .error(let error)? = envelope?.body {
            if status == CENTRAID_PANICKED {
                throw Failure.poisoned(diagnosticID: error.diagnosticID, sentence: error.sentence)
            }
            throw Failure.refused(error)
        }
        switch status {
        case CENTRAID_OK:
            if case .response(let response)? = envelope?.body { return response }
            throw Failure.malformed("an OK call without a response")
        case CENTRAID_CLOSED: throw Failure.closed
        default: throw Failure.malformed("centraid_call answered \(status)")
        }
    }

    private nonisolated func startPump() {
        let raw = self.raw
        let sink = updateSink
        let roomSink = self.roomSink
        let effectStream = self.effectSink
        let changeStream = self.changeSink
        let notifySink = self.notifySink
        let restoreSink = self.restoreSink
        let stopping = stoppingPump
        let pending = pendingCalls
        pending.enter()
        let thread = Thread {
            defer { pending.leave() }
            while !stopping.withLock({ $0 }) {
                var out: UnsafeMutablePointer<UInt8>?
                var outLength = 0
                let status = centraid_next_event(raw.pointer, 1000, &out, &outLength)
                let bytes = out.map { Data(bytes: $0, count: outLength) }
                if let out { centraid_free(out, outLength) }
                if status == CENTRAID_TIMEOUT { continue }
                guard status == CENTRAID_OK else { break }
                if let bytes,
                    let envelope = try? Centraid_Core_V1_Envelope(serializedBytes: bytes),
                    case .event(let event)? = envelope.body
                {
                    switch event.kind {
                    case .screen(let update)?:
                        sink.yield(update)
                    case .room(let shown)?:
                        roomSink.yield(shown)
                    case .effect(let effect)?:
                        effectStream.yield(effect)
                    case .change(let change)?:
                        changeStream.yield(change)
                    case .notify(let schedule)?:
                        notifySink.yield(schedule)
                    case .restoreBytes(let bytes)?:
                        restoreSink.yield(bytes)
                    default:
                        break
                    }
                }
            }
            sink.finish()
            roomSink.finish()
            effectStream.finish()
            changeStream.finish()
            notifySink.finish()
            restoreSink.finish()
        }
        thread.name = "org.centraid.core.events"
        thread.stackSize = CoreLane.stackBytes
        thread.start()
    }
}
