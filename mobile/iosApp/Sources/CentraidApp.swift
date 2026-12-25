import SwiftUI

/// The iOS composition root (#1020, D-1020-E1; #1135).
///
/// **The views own nothing.** Every one of them draws a `ViewState` Rust made and
/// forwards events; the screens, the vaults, the passes and the imports are Rust's
/// (`crates/screens`), and this file is the only one that knows the stack.
///
/// ONE ROOT STACK, NO TAB BAR — apps are covers over Home. That is a product
/// ruling, not a SwiftUI preference.
#if os(iOS)
@main
struct CentraidApp: App {
    /// Installs launch-time delegates before SwiftUI scenes connect. See `AppDelegate.swift`.
    @UIApplicationDelegateAdaptor(CentraidAppDelegate.self) private var appDelegate
    /// THE PROCESS'S ONE SHELL, not a fresh one: a background relaunch may
    /// already have made it (`ShellModel.shared`).
    @StateObject private var shell = ShellModel.shared
    @StateObject private var documentPreview = DocumentPreview.shared
    @StateObject private var launch = LaunchHandoff.shared
    /// WHAT THE SCENE PHASE DECIDES (#1029 §1; #1080): the SWITCHER MASK, which
    /// was never about the network (a phone in the app switcher must not show a
    /// member's rows in a snapshot the OS keeps), and the app's lifecycle, which
    /// Rust hears (`AppLifecycle`: the Locker relocks, the pass service runs its
    /// background pass under the grace iOS gives a leaving app).
    @Environment(\.scenePhase) private var scenePhase

    /// REGISTER THE BACKGROUND HANDLERS BEFORE ANYTHING SUBMITS ONE (#1029 W18-1).
    ///
    /// iOS requires every `BGTaskScheduler` launch handler to be installed
    /// before the app finishes launching, and raises
    /// `NSInternalInconsistencyException` — which **terminates the app**, rather
    /// than failing the task — for a submit whose identifier has no handler.
    init() {
        BackgroundPasses.register()
        #if os(iOS)
        FilePerformer.removeAbandonedCopies()
        #endif
    }

    var body: some Scene {
        WindowGroup {
            NavigationStack(path: $shell.path) {
                ShellRoot(shell: shell)
                    .navigationDestination(for: ShellModel.Route.self) { route in
                        Group {
                            switch route {
                            // A SCREEN RUST OWNS, drawn from its view state.
                            case let .rust(entry):
                                RustScreenHost(shell: shell, entry: entry)
                            }
                        }
                    }
            }
            .id(shell.stackEpoch)
            .environment(\.launchHandoff, LaunchHandoffState(hidesTarget: launch.hidesTarget))
            .overlayPreferenceValue(LaunchTargetKey.self) { target in
                if launch.phase != .done {
                    GeometryReader { proxy in
                        LaunchOverlay(
                            launch: launch,
                            target: target.map { proxy[$0.anchor] },
                            targetIsMark: target?.isMark ?? true,
                            screen: proxy.size
                        )
                    }
                    .ignoresSafeArea()
                }
            }
            // A SCREEN RUST SAYS IS A SHEET (`Route.sheet`), over the page that opened it.
            .sheet(item: $shell.sheet) { entry in
                RustScreenHost(shell: shell, entry: entry)
                    .kitRootTint()
            }
            .kitRootTint()
            .fullScreenCover(item: documentPreview.binding) { showing in
                DocumentViewer(showing: showing) { documentPreview.binding.wrappedValue = nil }
                    .kitRootTint()
            }
            .onOpenURL { shell.handleOpenURL($0) }
            // THE SWITCHER MASK. Leaving the foreground paints an opaque mask
            // — not cosmetic: the snapshot iOS keeps for the app switcher is
            // taken once the scene reaches `.background`, of whatever is on
            // screen at that moment, and the mask is what it captures.
            .overlay { if shell.masked { Color.black.ignoresSafeArea() } }
            // THE MEMBER'S APPEARANCE (R-CHROME-7): nil follows the phone.
            .background(WindowAppearance(scheme: shell.preferredScheme ?? ShellModel.uiTestScheme))
            // THE SYSTEM TEXT SIZE, CAPPED ONCE (design/behaviour.md § Accessibility): every
            // role but `band` follows it up to `xxxLarge`, here and nowhere else.
            .kitScaledFont(CentraidScale.rowSize)
            .dynamicTypeSize(...Theme.textSizeCap)
            .onChange(of: scenePhase) { _, phase in
                switch phase {
                case .active:
                    shell.unmask()
                    shell.lifecycle(foreground: true)
                    Task { await shell.rooms?.drainShareInbox() }
                // `.background` ONLY, never `.inactive` (R-1047-L1's rule for
                // the lock, applied to the mask): the Locker's own Face ID
                // prompt makes the scene inactive, and a mask there blacked out
                // the screen behind the prompt.
                case .background:
                    shell.mask()
                    shell.lifecycle(foreground: false)
                case .inactive:
                    break
                @unknown default:
                    shell.mask()
                }
            }
        }
    }
}

/// THE BACKUP PLACE: a band tab of its own, so its page stands on the band and has no back key
/// (design/behaviour.md § App roots); the other two places are rooms under `RoomHostView`.
private struct BackupPlaceView: View {
    let shell: ShellModel
    @ObservedObject var store: ScreenStore

    var body: some View {
        if store.navigation?.selectedTab == RustScreens.backupTab,
           let instance = store.entries(of: RustScreens.backupTab).first?.instance {
            RustScreenView(shell: shell, store: store, instance: instance, entry: nil)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Surface.page.ignoresSafeArea())
                .overlay(alignment: .bottom) {
                    HomeBand(
                        places: (store.navigation?.band.tabs ?? []).map { tab in
                            BandPlace(id: tab.tab, label: tab.label, spoken: tab.spoken, iconKey: tab.iconKey, selected: tab.selected)
                        },
                        onSelect: { shell.selectBandPlace($0) }
                    )
                    .frame(maxWidth: .infinity)
                    .bandStrip()
                }
        }
    }
}

private struct ShellRoot: View {
    @ObservedObject var shell: ShellModel

    var body: some View {
        if let rooms = shell.rooms {
            if let screens = shell.screens {
                ShellPlaces(shell: shell, rooms: rooms, screens: screens)
            } else {
                RoomHostView(store: rooms)
            }
        } else if shell.vaultDamaged {
            VaultDamagedView()
                .onAppear { LaunchHandoff.shared.firstScreenDrawn() }
        } else if shell.vaultUnopened {
            VaultDamagedView(issue: .unavailable, proceed: shell.openCore)
                .onAppear { LaunchHandoff.shared.firstScreenDrawn() }
        } else {
            BarePaper()
        }
    }
}

private struct ShellPlaces: View {
    @ObservedObject var shell: ShellModel
    @ObservedObject var rooms: RoomStore
    @ObservedObject var screens: ScreenStore
    @Environment(\.scenePhase) private var scenePhase

    private var backupSelected: Bool { screens.navigation?.selectedTab == RustScreens.backupTab }
    private var roomInFront: Bool {
        scenePhase == .active && !backupSelected && shell.path.isEmpty && shell.sheet == nil
    }

    var body: some View {
        if let issue = screens.vaultIssue {
            VaultDamagedView(
                issue: issue, proceed: screens.continueVaultLaunch,
                restoreCopy: screens.restoreSeparateVaultCopy
            )
                .onAppear { LaunchHandoff.shared.firstScreenDrawn() }
        } else {
            RoomHostView(store: rooms)
                .environment(\.roomsCovered, backupSelected)
                .accessibilityHidden(backupSelected)
                .allowsHitTesting(!backupSelected)
                .overlay {
                    BackupPlaceView(shell: shell, store: screens)
                }
                .task(id: roomInFront ? rooms.agingInstance : nil) {
                    if roomInFront, let instance = rooms.agingInstance { await rooms.keepTime(of: instance) }
                }
        }
    }
}
#endif

/// `preferredColorScheme` holds the clock and battery to its scheme too, and left them black over photographs.
private struct WindowAppearance: UIViewRepresentable {
    let scheme: ColorScheme?

    func makeUIView(context: Context) -> Holder { Holder() }

    func updateUIView(_ holder: Holder, context: Context) { holder.style = UIUserInterfaceStyle(scheme) }

    final class Holder: UIView {
        var style = UIUserInterfaceStyle.unspecified { didSet { apply() } }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            apply()
        }

        private func apply() { window?.overrideUserInterfaceStyle = style }
    }
}
