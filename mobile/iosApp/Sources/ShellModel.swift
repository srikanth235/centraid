import Combine
import Foundation
import SwiftUI
import UIKit

/// THE PROCESS'S ONE CORE AND THE SHELL OVER IT (#1020, D-1020-E1; #1135).
///
/// The shell opens ONE core over the directory the phone's vaults live in
/// (`{"shelf": dir}`, `CoreConfig::fronting`): the front holds no vault, and the
/// Rust shelf (`crates/screens/src/vault`) opens every vault under it, keys each
/// from the phone's secrets (`SecretBatch`, `SecretStores`), rests, wakes, founds
/// and forgets them, and sends every request about a vault to the vault in front.
/// One `ScreenStore` draws from it and performs every effect it asks for. Nothing
/// here decides: what this class keeps is SwiftUI's half (the stack it mirrors,
/// the switcher mask, the window's scheme) and the platform's facts it reports.
///
/// **`call` never runs here.** Every request goes through `Core`, off the main
/// thread, and the core asserts it is not on the UI thread.
@MainActor
final class ShellModel: ObservableObject {
    /// ONE PER PROCESS, AND REACHABLE WITHOUT A SCENE (#1080).
    ///
    /// A background relaunch (a `BGProcessingTask` or `BGAppRefreshTask`) may
    /// never connect a scene, so `BackgroundPasses` reaches the shell here rather
    /// than through SwiftUI's `@StateObject`, which `CentraidApp` points at this
    /// same instance. Two shells would be two openers of the vault directory, and
    /// the second would be refused every file the first holds.
    static let shared = ShellModel()

    enum Route: Hashable {
        /// A SCREEN RUST OWNS (#1135), drawn from the view state Rust sends
        /// (`RustScreenHost`). Pushing it opens the route on Rust's stack;
        /// popping it reports the pop.
        case rust(RustEntry)
    }

    @Published var path: [Route] = [] {
        didSet {
            if path != oldValue {
                rustPopped(from: oldValue)
            }
        }
    }

    /// A SCREEN THE ROUTE SAYS IS A SHEET (`Route.sheet`): Money's target, Photos' picker. It is
    /// presented over whatever page opened it and never joins `path`; Rust still holds it on its
    /// stack, so closing it by any road (its X, a swipe down, `finished`) reports the pop.
    @Published var sheet: RustEntry? {
        didSet {
            if sheet != oldValue { sheetClosed(oldValue) }
        }
    }

    @Published private(set) var screens: ScreenStore?
    @Published private(set) var rooms: RoomStore?
    /// THE VAULT FILE IS DAMAGED (`CENTRAID_VAULT_DAMAGED` at open): no core exists, so the root
    /// draws `VaultDamagedView` in place of bare paper. Set once, at launch.
    @Published private(set) var vaultDamaged = false
    /// The core did not open for any other reason: the root says so and offers to try again.
    @Published private(set) var vaultUnopened = false
    /// A restore reopen succeeded and Home has yet to be told to enter the restore entry.
    private var restoreAsked = false
    /// The instance Rust opened for each Rust entry on `path`, by entry token.
    @Published private(set) var rustInstances: [Int: UInt64] = [:]
    /// Bumped to make the app's `NavigationStack` start again, empty, when it still draws a page the core closed.
    @Published private(set) var stackEpoch = 0
    /// A PAGE THE CORE CLOSED LEAVES THE STACK (#1202, S13): a restore closes every screen, and SwiftUI kept
    /// drawing the words page as bare paper with a back key. The entry leaves `path` (and the sheet), and the
    /// stack is rebuilt so it stops drawing what `path` no longer holds.
    func dropClosedPage(_ entry: RustEntry) {
        Self.dropClosed(entry, path: &path, sheet: &sheet, epoch: &stackEpoch)
    }

    /// The rule itself, on plain values so a test needs no core.
    static func dropClosed(_ entry: RustEntry, path: inout [Route], sheet: inout RustEntry?, epoch: inout Int) {
        if sheet == entry { sheet = nil }
        path.removeAll { $0 == .rust(entry) }
        epoch += 1
    }
    static func leaves(_ entry: RustEntry, path: [Route], sheet: RustEntry?) -> Bool {
        sheet == entry || path.last == .rust(entry)
    }

    private var rustOpening: Set<Int> = []
    /// THE SWITCHER MASK: painted on `.background`, so the snapshot iOS keeps
    /// for the app switcher shows no rows (`CentraidApp`).
    @Published var masked = false

    func mask() { masked = true }

    func unmask() { masked = false }

    /// THE PLACES OF THE BAND, as Rust selects them (`Navigation.selected_tab`).
    enum Tab: Hashable {
        case home, backup
    }

    /// Which place the band's root shows: Rust's selection.
    var tab: Tab {
        switch screens?.navigation?.selectedTab {
        case RustScreens.backupTab?: return .backup
        default: return .home
        }
    }

    /// THE SCHEME THE WINDOW IS HELD TO, or nil to follow the phone (R-CHROME-7). Rust keeps the
    /// choice beside the vault, which opens after the first frame, so the last one is drawn until then.
    @Published private(set) var preferredScheme = LastAppearance.scheme
    /// REOPEN FOR RESTORE: the single place the core's `restoreDamaged` key is sent. The damaged
    /// screen's button calls it: open again over the same shelf with the key, and on success attach
    /// the core and let Home enter the Rust restore entry. If the open fails again the damaged
    /// screen stays.
    func reopenForRestore() {
        rooms?.clearWidgetSnapshots()
        let directory = Self.vaultDirectory
        var configuration = Self.configuration(directory)
        configuration.restoreDamaged = true
        Task.detached(priority: .userInitiated) {
            do {
                let core = try Core.open(configuration)
                VaultFileProtection.secure(directory: directory)
                await MainActor.run {
                    let model = ShellModel.shared
                    model.restoreAsked = true
                    model.vaultDamaged = false
                    model.attach(core)
                }
            } catch {
                NSLog("centraid: the reopen for restore did not open: %@", String(describing: error))
            }
        }
    }

    private static func configuration(_ directory: String) -> Core.Configuration {
        let folder = fillFolder
        if let folder { VaultFileProtection.secure(fill: folder) }
        return Core.Configuration(shelf: directory, devSeed: devSeedHex, fillFolder: folder?.path)
    }

    /// A UI test's copy of the vaults never becomes what this phone fills.
    private static var fillFolder: URL? {
        #if DEBUG
        if uiTestRoster != nil { return nil }
        #endif
        return LockerFillStore.folder
    }

    func openCore() {
        let directory = Self.vaultDirectory
        let configuration = Self.configuration(directory)
        vaultUnopened = false
        Task.detached(priority: .userInitiated) {
            do {
                NotificationStartupTrace.mark(.coreOpenStarted)
                let core = try Core.open(configuration)
                NotificationStartupTrace.mark(.coreOpenCompleted)
                VaultFileProtection.secure(directory: directory)
                await MainActor.run { ShellModel.shared.attach(core) }
            } catch Core.Failure.vaultDamaged {
                NSLog("centraid: the vault is damaged")
                await MainActor.run {
                    WidgetSession.unopened()
                    ShellModel.shared.vaultDamaged = true
                }
            } catch {
                NotificationStartupTrace.mark(.coreOpenCompleted, succeeded: false)
                NSLog("centraid: the core did not open: %@", String(describing: error))
                await MainActor.run {
                    WidgetSession.unopened()
                    ShellModel.shared.vaultUnopened = true
                }
            }
        }
    }

    /// THE LINK AND THE CHARGER, reported to the pass scheduler (`PassFacts.swift`).
    private let links = LinkReporter()
    private var enteredBackground: NotificationObservation?
    private var memoryWarning: NotificationObservation?
    private var chatFacts: ChatDeviceFacts?
    private var environmentChanges: [NotificationObservation] = []

    init() {
        NotificationStartupTrace.mark(.shellModelInitStarted)
        // **NOTHING UNDER THIS DIRECTORY GOES INTO iCLOUD BACKUP** (#1029, F5).
        // Once before the core opens, so the directory itself carries the
        // attribute, once after, so what the core just made carries it too, and
        // again on the way to the background: iOS does not inherit
        // `isExcludedFromBackup`, so each item needs it in its own right
        // (`VaultFileProtection` names every one, R-1029-8).
        let directory = Self.vaultDirectory
        VaultFileProtection.secure(directory: directory)
        LaunchHandoff.shared.hadVault = VaultLoading.hasVault(in: directory)
        openCore()
        enteredBackground = NotificationObservation(NotificationCenter.default.addObserver(
            forName: UIApplication.didEnterBackgroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            VaultFileProtection.secure(directory: directory)
            MainActor.assumeIsolated { self?.screens?.unloadAssistModel() }
        })
        // THE OS ASKING FOR MEMORY BACK IS THE ONLY THING THAT CLOSES A VAULT'S
        // CORE (#1025 S7-13, ruling F): the shelf closes every core but the one
        // in front, and a rested vault reopens on its next use.
        memoryWarning = NotificationObservation(NotificationCenter.default.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.screens?.memoryWarning() }
        })
        // THE ZONE OR THE CLOCK CHANGED UNDER A RUNNING APP (#1185): Rust re-arms the
        // reminders from the environment it is told, so tell it again. `TimeZone.current`
        // caches the zone it first read, so the cache is dropped before the report.
        environmentChanges = [
            NSNotification.Name.NSSystemTimeZoneDidChange,
            UIApplication.significantTimeChangeNotification,
            // The 12 or 24 hour switch in Settings posts this one (#1202), as Android's observer of
            // `TIME_12_24` does: every time Rust words follows the phone's clock at once.
            NSLocale.currentLocaleDidChangeNotification,
        ].map { name in
            NotificationObservation(NotificationCenter.default.addObserver(
                forName: name,
                object: nil,
                queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated {
                    NSTimeZone.resetSystemTimeZone()
                    self?.screens?.reportEnvironment()
                }
            })
        }
    }

    /// WHERE THIS DEVICE'S VAULTS LIVE. Documents and not Caches: a vault is the
    /// member's data, and the one directory iOS promises not to evict is this one.
    /// The DIRECTORY is the roster (one directory per vault), and Rust reads it.
    static var vaultDirectory: String {
        #if DEBUG
        if let roster = uiTestRoster { return roster }
        #endif
        return FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].path
    }

    #if DEBUG
    /// A UI TEST'S OWN COPY OF THE VAULTS, IN A DEBUG BUILD ONLY.
    ///
    /// A UI test that types into an app must never leave rows in the member's vault. When the launch
    /// names a run (`CENTRAID_UI_TEST_RUN` in the environment, or a Maestro flow's `centraidUiTestRun`
    /// argument), the run's first launch clones the vaults into
    /// a scratch roster, its relaunches reuse that copy, and the copies of earlier runs are removed.
    private static let uiTestRoster: String? = {
        let process = ProcessInfo.processInfo
        let argument = process.arguments.firstIndex { $0 == "centraidUiTestRun" || $0 == "-centraidUiTestRun" }
            .flatMap { process.arguments.indices.contains($0 + 1) ? process.arguments[$0 + 1] : nil }
        guard let run = process.environment["CENTRAID_UI_TEST_RUN"] ?? argument, !run.isEmpty,
              !run.contains("/"), !run.hasPrefix(".") else { return nil }
        let files = FileManager.default
        let runs = files.temporaryDirectory.appendingPathComponent("centraid-ui-test-runs", isDirectory: true)
        let roster = runs.appendingPathComponent(run, isDirectory: true)
        if files.fileExists(atPath: roster.path) { return roster.path }
        for stale in (try? files.contentsOfDirectory(at: runs, includingPropertiesForKeys: nil)) ?? [] {
            try? files.removeItem(at: stale)
        }
        do {
            try files.createDirectory(at: roster, withIntermediateDirectories: true)
            let documents = files.urls(for: .documentDirectory, in: .userDomainMask)[0]
            for item in try files.contentsOfDirectory(at: documents, includingPropertiesForKeys: nil) {
                try files.copyItem(at: item, to: roster.appendingPathComponent(item.lastPathComponent))
            }
        } catch {
            NSLog("centraid: the UI test's copy of the vaults failed: %@", String(describing: error))
        }
        return roster.path
    }()
    #endif

    /// THE DEMO VAULT'S SEED, HANDED TO A DEBUG BUILD AT LAUNCH (#1047 W2).
    ///
    /// `mobile/scripts/demo-vault.sh ios` relaunches the app with
    /// `SIMCTL_CHILD_CENTRAID_DEV_SEED` set to what `seed-demo-vault` printed; the
    /// shelf stores it where a real seed lives (`devSeed`). A release build
    /// compiles `nil` here and carries nothing of the demo's.
    static var devSeedHex: String? {
        #if DEBUG
        ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        #else
        nil
        #endif
    }

    /// THE APPEARANCE A UI TEST ASKS FOR, HONOURED BY A DEBUG BUILD ONLY (#1202).
    ///
    /// `XCUIDevice.appearance` is a request to the simulator's system settings, and on a CI runner it
    /// did not take (the dark audit drew a light app on every try). The audit hands the app the scheme
    /// itself (`CENTRAID_UI_APPEARANCE` = `light` or `dark`, in the launch environment), and the app
    /// holds it on its own window the way a member's Appearance choice does, so the audit audits what
    /// it says whatever the simulator thinks. A member's own choice (Keychain) wins; a release build
    /// compiles `nil` here and reads no environment.
    static var uiTestScheme: ColorScheme? {
        #if DEBUG
        switch ProcessInfo.processInfo.environment["CENTRAID_UI_APPEARANCE"] {
        case "light": .light
        case "dark": .dark
        default: nil
        }
        #else
        nil
        #endif
    }

    // MARK: The store

    /// THE CORE IS OPEN: one store over it, and every road from the platform to
    /// Rust attached to it.
    private func attach(_ core: Core) {
        NotificationStartupTrace.mark(.coreAttachStarted)
        let store = ScreenStore(core: core)
        let lockerFill = Self.fillFolder.map { LockerFill(core: core, folder: $0) }
        let roomStore = RoomStore(core: core, lockerFill: lockerFill)
        store.onOpenRoute = { [weak self] route in self?.open(route) }
        store.onHomeAppeared = { [weak self] in
            if self?.restoreAsked == true {
                self?.restoreAsked = false
                self?.screens?.sendHome(.restore(.init()))
            }
        }
        store.onClosed = { [weak self] instances in self?.rustClosed(instances) }
        store.onNotificationsChanged = { [weak roomStore] in
            Task { await roomStore?.refreshWidgetSnapshots() }
        }
        roomStore.onOpenScreenRoute = { [weak self] route in self?.open(route) }
        roomStore.onAppearanceChanged = { [weak self] scheme in
            LastAppearance.scheme = scheme
            if self?.preferredScheme != scheme { self?.preferredScheme = scheme }
        }
        screens = store
        rooms = roomStore
        WidgetSession.observe()
        ChatModelDownloader.shared.onProgress = { [weak roomStore] asset, done, total, waiting in
            roomStore?.reportDownloadProgress(fileName: asset.fileName, done: done, total: total, waiting: waiting)
        }
        let facts = ChatDeviceFacts { [weak roomStore] facts in await roomStore?.reportDeviceFacts(facts) ?? false }
        chatFacts = facts
        roomStore.onChatRoomShown = { [weak facts] in facts?.refresh(force: true) }
        let openURLs = queuedOpenURLs
        queuedOpenURLs.removeAll()
        for item in openURLs { handleOpenURL(item.url, ownerVaultID: item.ownerVaultID) }
        links.start(store)
        NotificationStartupTrace.mark(.coreAttachCompleted)
        Task {
            store.reportEnvironment()
            guard await BackgroundPasses.start(store: store) else {
                NotificationStartupTrace.mark(.storePublished, succeeded: false)
                return
            }
            NotificationStartupTrace.mark(.storePublished)
            storeStarted = true
            lockerFill?.say()
            let queued = queuedFacts
            queuedFacts = []
            for fact in queued { store.report(fact) }
            await Notifications.launch(core: core)
            await roomStore.refreshWidgetSnapshots()
            await Notifications.drain(store)
        }
    }

    // MARK: Facts from outside the app

    /// FACTS THE PLATFORM REPORTED BEFORE THE STORE WAS UP (#1173). An App Intent can
    /// launch the app and run `perform()` before the core is open; the fact waits here
    /// and is delivered, in order, once the store has started.
    private var queuedFacts: [Centraid_Core_V1_ShellFact.OneOf_Fact] = []
    private var queuedOpenURLs: [(url: URL, ownerVaultID: String)] = []
    private var storeStarted = false

    /// Report a fact from outside a view (an App Intent): straight to Rust through the
    /// store when it is running, queued until it is when it is not.
    func reportWhenReady(_ fact: Centraid_Core_V1_ShellFact.OneOf_Fact) {
        if storeStarted, let screens {
            screens.report(fact)
        } else {
            queuedFacts.append(fact)
        }
    }

    /// Chat is a room, not a stack of the screen runtime, which refuses to select it. The rooms wait under
    /// Backup with whatever was in front, so Home also opens Home.
    func selectBandPlace(_ id: String) {
        switch id {
        case RustScreens.chatTab:
            leaveBackup()
            Task { await rooms?.open(key: RustScreens.chatTab) }
        case RustScreens.homeTab:
            Task {
                await rooms?.open(key: RustScreens.homeTab, root: true)
                screens?.selectTab(id)
            }
        default:
            screens?.selectTab(id)
        }
    }

    /// Rooms draw under the Backup place, so one opened from there needs Home in front.
    private func leaveBackup() {
        if tab == .backup { screens?.selectTab(RustScreens.homeTab) }
    }

    func handleOpenURL(_ url: URL, ownerVaultID: String? = nil) {
        let owner = ownerVaultID ?? Self.ownerVaultID(from: url) ?? ""
        guard let rooms else {
            queuedOpenURLs.append((url, owner))
            return
        }
        leaveBackup()
        Task { await rooms.open(deepLink: url, ownerVaultId: owner) }
    }

    static func ownerVaultID(from url: URL) -> String? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let values = components.queryItems?.filter({ $0.name == "owner_vault_id" }),
              values.count == 1,
              let value = values[0].value,
              !value.isEmpty else { return nil }
        return value
    }

    static func isBackupRoot(_ route: Centraid_Core_V1_Route) -> Bool {
        guard case .backupHome(let home)? = route.args else { return false }
        return home == Centraid_Core_V1_BackupHomeRoute()
    }

    /// Push a route Rust built onto the shell's stack (a row's `route`).
    func open(_ route: Centraid_Core_V1_Route) {
        if Self.isBackupRoot(route) {
            screens?.selectTab(RustScreens.backupTab)
            return
        }
        if route.sheet {
            // ON THE STACK OF THE PLACE THE MEMBER IS IN, so Chat stays under its sheet.
            sheet = RustEntry.make(route, tab: tab == .backup ? RustScreens.backupTab : RustScreens.homeTab)
            return
        }
        // A PAGE OPENED FROM BACKUP LIVES ON BACKUP'S STACK, as on Android (`push(tab = activeTab())`):
        // on Home's it selected Home under the page, so Cancel or Done on the pairing page landed on Home
        // and not back on Backup (#1202, S13).
        path.append(.rust(RustEntry.make(route, tab: tab == .backup ? RustScreens.backupTab : RustScreens.homeTab)))
    }

    /// Open a Rust entry's route on Rust's stack, once, and remember its instance.
    func openRust(_ entry: RustEntry) async {
        guard let screens, rustInstances[entry.token] == nil, !rustOpening.contains(entry.token) else { return }
        rustOpening.insert(entry.token)
        defer { rustOpening.remove(entry.token) }
        guard let instance = await screens.open(tab: entry.tab, route: entry.route) else { return }
        // Popped while the push was in flight: Rust is told at once.
        guard path.contains(.rust(entry)) || sheet == entry else {
            screens.popped(tab: entry.tab, instance: instance)
            return
        }
        rustInstances[entry.token] = instance
    }

    /// THE APPS' HOME CONTROL: every page above Home's root goes. The path empties (SwiftUI's own
    /// stack, which `rustPopped` reports as `NavPopped` for the lowest entry) and Rust is told the
    /// move itself, as Compose tells it: `NavPopToRoot` closes whatever is left above the root.
    func popToRoot() {
        sheet = nil
        guard !path.isEmpty else { return }
        path.removeAll()
        screens?.popToRoot(tab: RustScreens.homeTab)
    }

    /// RUST CLOSED INSTANCES: the pages drawing them leave `path`. A closed instance has no view
    /// state left to draw, so the entry would stay as bare paper over Home (the vault just made
    /// closes its own page this way). Rust already dropped them, so it is not told `NavPopped`.
    private func rustClosed(_ instances: [UInt64]) {
        let gone = Set(instances)
        if let open = sheet, let instance = rustInstances[open.token], gone.contains(instance) {
            rustInstances[open.token] = nil
            sheet = nil
        }
        let entries = path.compactMap { route -> RustEntry? in
            if case let .rust(entry) = route, let instance = rustInstances[entry.token], gone.contains(instance) {
                return entry
            }
            return nil
        }
        guard !entries.isEmpty else { return }
        for entry in entries { rustInstances[entry.token] = nil }
        path.removeAll { route in
            if case let .rust(entry) = route { return entries.contains(entry) }
            return false
        }
    }

    /// A Rust entry left `path` (a back control, a swipe, Home): Rust drops its
    /// instance and everything above it. The lowest one removed is enough.
    private func rustPopped(from old: [Route]) {
        guard let screens else { return }
        let removed = old.compactMap { route -> RustEntry? in
            if case let .rust(entry) = route, !path.contains(route) { return entry }
            return nil
        }
        guard let lowest = removed.first else { return }
        for entry in removed { rustOpening.remove(entry.token) }
        guard let instance = rustInstances[lowest.token] else { return }
        for entry in removed { rustInstances[entry.token] = nil }
        screens.popped(tab: RustScreens.homeTab, instance: instance)
    }

    /// The sheet left (its X, a swipe down, `finished`, Home): Rust drops its instance.
    private func sheetClosed(_ old: RustEntry?) {
        guard let old else { return }
        rustOpening.remove(old.token)
        guard let instance = rustInstances[old.token] else { return }
        rustInstances[old.token] = nil
        screens?.popped(tab: old.tab, instance: instance)
    }

    // MARK: Lifecycle

    /// THE APP CAME FORWARD OR LEFT: Rust hears it (the Locker relocks on leaving,
    /// the pass service decides what coming back is worth, the follow coordinator
    /// follows every phone store the member connected).
    func lifecycle(foreground: Bool) {
        rooms?.lifecycle(foreground: foreground)
        guard let screens else { return }
        if foreground {
            screens.reportEnvironment()
        }
        screens.lifecycle(foreground: foreground)
        if foreground {
            Task { [weak self] in
                guard let self, let screens = self.screens else { return }
                await Notifications.launch(core: screens.notifyCore)
                await self.rooms?.refreshWidgetSnapshots()
            }
        }
    }
}

enum LastAppearance {
    private static let key = "centraid.appearance"

    static var scheme: ColorScheme? {
        get {
            switch UserDefaults.standard.string(forKey: key) {
            case "light": .light
            case "dark": .dark
            default: nil
            }
        }
        set { UserDefaults.standard.set(newValue.map { $0 == .dark ? "dark" : "light" }, forKey: key) }
    }
}
