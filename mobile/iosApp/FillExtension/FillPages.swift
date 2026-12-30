import Foundation
import LocalAuthentication
import SwiftUI

/// The page over another app. The core says what is on it and what it asks of the phone; this sends the
/// member's taps, checks the owner, and passes the answer on.
@MainActor final class FillPages: ObservableObject {
    @Published private(set) var shown: Centraid_Core_V1_RoomShown?
    /// The page is not in front, or its picture is being taken: the padlock stands alone.
    @Published var covered = false

    let typing = RoomTyping()
    private let core: FillCore?
    private let finish: (Centraid_Core_V1_ShellFillAnswer.OneOf_Answer) -> Void
    private var checking: LAContext?
    private var idle: Task<Void, Never>?
    private var inFront = false
    private var asked: (effect: Centraid_Core_V1_ShellEffect, reason: String)?

    init(finish: @escaping (Centraid_Core_V1_ShellFillAnswer.OneOf_Answer) -> Void) {
        core = LockerFillStore.folder.flatMap(FillCore.init(folder:))
        self.finish = finish
    }

    var asksOwner: Bool { checking != nil }

    func start(_ ask: Centraid_Core_V1_LockerFillRequest.OneOf_Kind) {
        guard let page = core?.fill(ask)?.room, !page.isEmpty else {
            finish(.ended(.init()))
            return
        }
        var open = Centraid_Core_V1_RoomOpen()
        open.key = page
        open.biometry = OwnerCheckOutcome.biometry
        open.timeZone = TimeZone.current.identifier
        take(core?.room(.open(open)))
    }

    /// iOS refuses an owner check asked before the page is in front.
    func appeared() {
        inFront = true
        guard let asked else { return }
        self.asked = nil
        Task { await checkOwner(asked.effect, reason: asked.reason) }
    }

    func tap(_ selector: String, field: String = "", seq: UInt64 = 0) {
        var tap = Centraid_Core_V1_RoomTap()
        tap.selectorID = selector
        tap.fieldSelectorID = field
        tap.seq = seq
        send(.tap(tap))
    }

    func change(_ selector: String, seq: UInt64, value: Centraid_Core_V1_RoomChange.OneOf_Value) {
        var change = Centraid_Core_V1_RoomChange()
        change.selectorID = selector
        change.seq = seq
        change.value = value
        send(.change(change))
    }

    /// The member went elsewhere: the core forgets the ask, the key and the password.
    func leave() {
        inFront = false
        asked = nil
        checking?.invalidate()
        checking = nil
        idle?.cancel()
        shown = nil
        lifecycle(.background)
    }

    private func lifecycle(_ phase: Centraid_Core_V1_RoomLifecycle.Phase) {
        take(core?.room(.lifecycle(.with { $0.phase = phase })))
    }

    private func send(_ event: Centraid_Core_V1_RoomEvent.OneOf_Kind) {
        guard let shown else { return }
        var sent = Centraid_Core_V1_RoomSend()
        sent.instance = shown.instance
        sent.event = .with { $0.kind = event }
        take(core?.room(.send(sent)))
    }

    private func take(_ answer: Centraid_Core_V1_RoomResponse?) {
        guard let answer else { return }
        if let last = answer.shown.last { shown = last }
        wait(answer.locksInMs)
        for effect in answer.effects { perform(effect) }
    }

    private func wait(_ milliseconds: UInt64) {
        idle?.cancel()
        guard milliseconds > 0 else { return }
        idle = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(milliseconds))
            guard !Task.isCancelled else { return }
            self?.lifecycle(.idle)
        }
    }

    private func perform(_ effect: Centraid_Core_V1_ShellEffect) {
        switch effect.kind {
        case .ownerCheck(let check)? where check.cancel:
            asked = nil
            checking?.invalidate()
            checking = nil
        case .ownerCheck(let check)? where !inFront:
            asked = (effect, check.reason)
        case .ownerCheck(let check)?:
            Task { await self.checkOwner(effect, reason: check.reason) }
        case .fillAnswer(let answer)?:
            idle?.cancel()
            finish(answer.answer ?? .ended(.init()))
        default:
            answered(effect, .failed(.with { $0.grant = .unavailable }))
        }
    }

    private func checkOwner(_ effect: Centraid_Core_V1_ShellEffect, reason: String) async {
        checking?.invalidate()
        let context = LAContext()
        checking = context
        var error: NSError?
        let available = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error)
        var passed = false
        if available {
            do {
                passed = try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
            } catch let refused {
                error = refused as NSError
            }
        }
        let key = passed ? await Self.key(knowing: context) : nil
        guard checking === context else { return }
        checking = nil
        if passed { give(key) }
        answered(effect, OwnerCheckOutcome.of(available: available, errorCode: error?.code, passed: passed))
    }

    /// Away from the page: iOS asks again itself when the check just made is not enough for it.
    private static func key(knowing context: LAContext) async -> Data? {
        let checked = CheckedOwner(context: context)
        return await Task.detached { LockerFillStore.key(knowing: checked.context) }.value
    }

    private struct CheckedOwner: @unchecked Sendable {
        let context: LAContext
    }

    /// The core keeps the key for this page alone. With none the page says to open Centraid.
    private func give(_ key: Data?) {
        var copy = Centraid_Core_V1_LockerFillCopy()
        copy.key = key ?? Data()
        _ = core?.fill(.copy(copy))
    }

    private func answered(
        _ effect: Centraid_Core_V1_ShellEffect, _ outcome: Centraid_Core_V1_ShellEffectResult.OneOf_Outcome
    ) {
        var result = Centraid_Core_V1_ShellEffectResult()
        result.effectID = effect.effectID
        result.outcome = outcome
        send(.effectResult(result))
    }
}
