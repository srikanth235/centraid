import UIKit
import WidgetKit

@MainActor
enum WidgetSession {
    private static var watching = false
    private static var pending: Set<String> = []
    private static var updating: Task<Void, Never>?
    private static var dirty = false
    private static var generation: UInt64 = 0

    static func observe() {
        guard !watching else { return }
        watching = true
        CFNotificationCenterAddObserver(CFNotificationCenterGetDarwinNotifyCenter(), nil, { _, _, _, _, _ in
            Task { @MainActor in
                WidgetSession.changed()
            }
        }, WidgetBook.signal as CFString, nil, .deliverImmediately)
    }

    /// Nothing saved from a vault stays on the Home Screen or with Siri when it is removed or does not open.
    static func clear() { front(nil) }

    /// The vault in front is `owner`'s now, or there is none: the saved cards of any other vault go.
    static func front(_ owner: String?, in directory: URL? = WidgetBook.home(), redraw: (String) -> Void = redraw) {
        guard let file = directory?.appendingPathComponent(WidgetBook.file),
              FileManager.default.fileExists(atPath: file.path) else { return }
        if let owner, WidgetBook.read(in: directory)?.owner == owner { return }
        generation &+= 1
        try? FileManager.default.removeItem(at: file)
        WidgetBook.kinds.forEach(redraw)
    }

    nonisolated static func redraw(_ kind: String) { WidgetCenter.shared.reloadTimelines(ofKind: kind) }

    @discardableResult
    static func changed() -> Task<Void, Never> {
        dirty = true
        if let updating { return updating }
        let worker = Task { @MainActor in
            while dirty {
                dirty = false
                if let owner = Notifications.widgetOwner, let current = ShellModel.shared.rooms,
                   let screen = ShellModel.shared.screens {
                    await sync(current, core: screen.notifyCore, owner: owner)
                }
            }
            updating = nil
        }
        updating = worker
        return worker
    }

    private static func placement(_ owner: String) async throws -> Set<String> {
        try await withCheckedThrowingContinuation { continuation in
            WidgetCenter.shared.getCurrentConfigurations { result in
                continuation.resume(with: result.map { configurations in
                    Set(configurations.compactMap { info -> String? in
                        if let ready = ReadyWidget.allCases.first(where: { $0.kind == info.kind }) {
                            return ready.id(info.family)
                        }
                        guard info.kind == WidgetBook.kind,
                              let config = info.widgetConfigurationIntent(of: ChooseMemberWidget.self),
                              let key = config.selection(info.family), key.hasPrefix(owner + "/") else { return nil }
                        return String(key.dropFirst(owner.count + 1))
                    })
                })
            }
        }
    }

    private static func sync(_ rooms: RoomStore, core: any ScreenCore, owner: String) async {
        generation &+= 1
        let revision = generation
        func current() -> Bool {
            revision == generation && Notifications.widgetOwner == owner && rooms === ShellModel.shared.rooms
        }
        do {
            var choices: [WidgetChoice] = []
            var cursor = ""
            repeat {
                let answer = try await core.widgetRequest(owner: owner, .choicesAfter(cursor))
                guard current() else { return }
                guard answer.hasChoices else { throw CocoaError(.fileReadUnknown) }
                choices += answer.choices.items.compactMap {
                    guard (1...3).contains($0.size.rawValue) else { return nil }
                    return WidgetChoice(id: owner + "/" + $0.id, title: $0.title, size: $0.size.rawValue)
                }
                cursor = answer.choices.next
            } while !cursor.isEmpty
            let chosen = try await placement(owner).subtracting(ReadyWidget.ids)
            guard current() else { return }
            var placed = Centraid_Core_V1_MemberWidgetPlacements()
            placed.ids = ReadyWidget.ids + [ReadyWidget.next] + chosen.sorted().prefix(WidgetBook.mostChosen)
            placed.ahead = true
            let result = try await core.widgetRequest(owner: owner, .replace(placed))
            guard current() else { return }
            guard result.hasSnapshot, result.snapshot.ownerVaultID == owner else { throw CocoaError(.fileReadUnknown) }
            let cards = result.snapshot.cards.filter { placed.ids.contains($0.id) }
            let pictures = await WidgetPictures(cards).load(
                photos: { await rooms.widgetPhotos($0, owner: owner) }, file: { await rooms.documentFile($0) }
            )
            guard current() else { return }
            let book = WidgetBook(
                owner: owner, choices: choices, cards: cards.compactMap { MemberCard($0, owner: owner) },
                pictures: pictures
            )
            try publish(book)
        } catch {
            if current() { clear() }
        }
    }

    static func publish(
        _ book: WidgetBook, in directory: URL? = WidgetBook.home(), redraw: (String) -> Void = redraw
    ) throws {
        guard let directory else { throw CocoaError(.fileNoSuchFile) }
        let old = WidgetBook.read(in: directory)
        guard old != book else { return }
        var url = directory.appendingPathComponent(WidgetBook.file)
        try JSONEncoder().encode(book).write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try url.setResourceValues(values)
        WidgetBook.kinds.filter { old?.part($0) != book.part($0) }.forEach(redraw)
    }

    private static func ready(_ owner: String) async -> (any ScreenCore)? {
        _ = ShellModel.shared
        guard let screen = await BackgroundPasses.installed(within: BackgroundPasses.installWaitSeconds) else { return nil }
        let core = screen.notifyCore
        for _ in 0..<50 {
            guard !Task.isCancelled, screen === ShellModel.shared.screens else { return nil }
            if let read = try? await core.widgetRequest(owner: owner, .choicesAfter("")), read.hasChoices {
                if Notifications.widgetOwner == nil { await Notifications.launch(core: core) }
                return Notifications.widgetOwner == owner ? core : nil
            }
            try? await Task.sleep(for: .milliseconds(80))
        }
        return nil
    }

    private static func prepared(_ selection: String) async -> (WidgetBook, any ScreenCore)? {
        guard let owner = WidgetBook.read()?.owner ?? Notifications.widgetOwner,
              selection.hasPrefix(owner + "/"), let core = await ready(owner) else { return nil }
        await changed().value
        guard !Task.isCancelled, Notifications.widgetOwner == owner, let book = WidgetBook.read(),
              book.owner == owner, book.card(selection) != nil else { return nil }
        return (book, core)
    }

    static func load(_ selection: String) async -> Bool {
        await prepared(selection) != nil
    }

    static func press(_ selection: String, token: String) async -> Bool {
        guard !token.isEmpty, pending.insert(token).inserted else { return true }
        defer { pending.remove(token) }
        if WidgetBook.read()?.card(selection)?.accepts(token, opening: false) == false { return true }
        return await dispatch(selection, token: token, opening: false)
    }

    static func open(_ selection: String, token: String) async {
        _ = ShellModel.shared
        if !token.isEmpty { _ = await dispatch(selection, token: token, opening: true) }
        else { changed() }
    }

    private static func dispatch(_ selection: String, token: String, opening: Bool) async -> Bool {
        guard let (book, core) = await prepared(selection), let rooms = ShellModel.shared.rooms,
              let card = book.card(selection) else { return false }
        guard card.accepts(token, opening: opening) else { return !opening }
        let id = String(selection.dropFirst(book.owner.count + 1))
        guard let ids = try? await placement(book.owner), ids.contains(id), !Task.isCancelled,
              Notifications.widgetOwner == book.owner, rooms === ShellModel.shared.rooms,
              WidgetBook.read()?.card(selection)?.accepts(token, opening: opening) == true else { return false }
        var tap = Centraid_Core_V1_MemberWidgetTap()
        tap.id = id
        tap.token = token
        guard let result = try? await core.widgetRequest(owner: book.owner, .tap(tap)),
              result.hasSnapshot, result.snapshot.ownerVaultID == book.owner,
              rooms === ShellModel.shared.rooms, Notifications.widgetOwner == book.owner else { return false }
        if !result.message.isEmpty { rooms.tell(result.message) }
        if opening && !result.openRoom.isEmpty {
            await rooms.openWidgetRoom(result.openRoom, owner: book.owner)
        }
        if opening, let url = URL(string: result.openURL), !result.openURL.isEmpty {
            await UIApplication.shared.open(url)
        }
        await changed().value
        return result.committed || !result.message.isEmpty || !result.openRoom.isEmpty || !result.openURL.isEmpty
    }
}
