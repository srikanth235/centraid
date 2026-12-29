package org.centraid.android

import org.centraid.android.session.closedSchemes
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.WindowInsets
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Log
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.SideEffect
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.core.view.WindowCompat
import androidx.fragment.app.FragmentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import org.centraid.android.kit.ClipboardDeadline
import org.centraid.android.kit.LaunchHandoff
import org.centraid.android.kit.LaunchOverlay
import org.centraid.android.kit.LaunchTick
import org.centraid.android.kit.VaultLoading
import org.centraid.android.session.ShellEffects.VaultIssue
import org.centraid.android.kit.LocalLaunchHandoff
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.OwnerPrompt
import org.centraid.android.notify.Notify
import org.centraid.android.notify.NotifyTaps
import org.centraid.android.room.PhotoLibraryChrome
import org.centraid.android.room.PhotoViewerChrome
import org.centraid.android.room.LocalWindowGround
import org.centraid.android.room.RoomClient
import org.centraid.android.share.ShareInReceiverActivity
import org.centraid.android.screens.RustRoot
import org.centraid.android.screens.words.VaultDamagedScreen
import org.centraid.android.kit.navigationFootPadding
import org.centraid.android.session.AppSession
import org.centraid.android.theme.CentraidTheme
import org.centraid.android.theme.LastAppearance
import org.centraid.android.theme.centraidDark
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The composition root (#1020, #1135). It names no screen and no destination: Rust holds every
 * route stack ([RustRoot]), Home is the `home` tab's root and apps are pages pushed over it. What
 * stays here is the activity's: holding the process's one session, the platform doors that need an
 * activity, and the system bars.
 */
// A `FragmentActivity` AND NOT A PLAIN `ComponentActivity` for one reason: Locker's unlock raises
// `BiometricPrompt`, which hosts itself in a fragment of the activity it is given (#1047, D-5).
public class MainActivity : FragmentActivity() {
    private val rust: RustRoot by lazy { RustRoot(LastAppearance.read(this)) }

    /**
     * THE OS ASKING FOR MEMORY BACK (#1025 S7-13). Every held vault's core is open so a switch is a
     * pointer move; the bound on that is this callback, and Rust's shelf closes every core but the
     * one in front. Every level, the trims a backgrounded process gets included.
     */
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        val open = AppSession.current.value ?: return
        open.scope.launch {
            open.screens.memoryWarning()
            if (level >= android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN ||
                level >= android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW
            ) {
                open.unloadAssistModel()
            }
        }
    }

    /** A clipboard read denied while the window was unfocused is retried when it becomes visible. */
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) ClipboardDeadline.sweep(applicationContext)
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        AppSession.current.value?.leaving()
    }

    override fun onResume() {
        super.onResume()
        RoomClient.biometry = OwnerPrompt.biometryWord(this)
        RoomClient.cannotOpen = closedSchemes(packageManager)
        OwnerPrompt.resumed.value = true
        AppSession.current.value?.foreground()
    }

    override fun onPause() {
        OwnerPrompt.resumed.value = false
        super.onPause()
    }

    /**
     * A tap on a notification, or the shortcut or widget button (#1173), reached an activity that was
     * already running: the tap is reported at once if the session is, else with the launch's.
     */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        NotifyTaps.note(intent)
        val open = AppSession.current.value ?: return
        open.scope.launch {
            if (intent.action == ShareInReceiverActivity.SHARE_READY) open.drainShareInbox()
            deliverShareFailure(open)
            NotifyTaps.flush(open.rooms, open.screens, open.notificationOwner)
        }
    }

    override fun onDestroy() {
        // BEFORE super: the composition is disposed (and its session released) inside it.
        if (isChangingConfigurations) AppSession.pinForRecreation()
        super.onDestroy()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        setTheme(R.style.Theme_Centraid)
        super.onCreate(savedInstanceState)
        val coldOpen = savedInstanceState == null && AppSession.current.value == null
        LaunchTick.arm(this, coldOpen)
        // Read once per process, before the first open makes a vault; a recreation keeps the answer.
        val hadVault = VaultLoading.hadVault ?: VaultLoading.hasVault(filesDir).also { VaultLoading.hadVault = it }
        val stillOpening = AppSession.current.value == null
        // A secret copied before the app was killed is cleared once its deadline has passed.
        ClipboardDeadline.sweep(applicationContext)
        // A TAP ON A NOTIFICATION launched this: reported once the session is up (below).
        NotifyTaps.note(intent)
        enableEdgeToEdge()
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
            window.isNavigationBarContrastEnforced = false
        }
        RoomClient.biometry = OwnerPrompt.biometryWord(this)
        RoomClient.noCamera = !packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
        RoomClient.cannotOpen = closedSchemes(packageManager)
        // Demo databases are developer fixtures, never content in a member's vault. Release may
        // have been built from a checkout that contains ignored local fixture assets.
        if (applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            placeDemoVaults()
        }
        // Demo vaults placed above for debug builds.
        // THE DEMO VAULT'S SEED, HANDED TO A DEBUG BUILD AT LAUNCH (#1047 W2):
        // `mobile/scripts/demo-vault.sh android` starts the activity with the public 24 demo
        // words' seed as an extra, and the shelf stores it where a real seed lives. A build that is
        // not debuggable never reads the extra.
        val devSeed = if (applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            intent?.getStringExtra(DEV_SEED_EXTRA)?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        } else {
            null
        }
        // A restored task brings its first launch's extras back; only a fresh launch may turn this on.
        if (savedInstanceState == null) org.centraid.android.kit.DevOwner.read(intent, devSeed)
        if (applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            intent?.getStringExtra(DEBUG_FACTS_EXTRA)?.let { org.centraid.android.kit.ChatDeviceFacts.debugText = it }
            intent?.getStringExtra(UI_TEST_RUN_EXTRA)?.let { AppSession.uiTestRun = it }
            intent?.getStringExtra(DEV_ROOM_EXTRA)?.let { AppSession.devRoom = it }
            AppSession.devEvents = intent?.getStringExtra(DEV_EVENTS_EXTRA).orEmpty()
                .split(',').map(String::trim).filter(String::isNotEmpty)
            intent?.getStringExtra(MOCK_MODEL_EXTRA)?.let { android.system.Os.setenv("CENTRAID_MOCK_MODEL", it, true) }
            intent?.getStringExtra(MOCK_MODEL_PACE_EXTRA)?.let { android.system.Os.setenv("CENTRAID_MOCK_MODEL_PACE_MS", it, true) }
            intent?.getStringExtra(DEV_FAIL_EXTRA)?.let { android.system.Os.setenv("CENTRAID_DEV_FAIL", it, true) }
        }
        setContent {
            // THE MEMBER'S APPEARANCE (R-CHROME-7) is Rust's: Home's header key flips it.
            val phoneDark = isSystemInDarkTheme()
            CentraidTheme(dark = rust.dark(phoneDark)) {
                val scope = rememberCoroutineScope()
                // THE PROCESS'S ONE SESSION, held for as long as this composition lives: opened here or
                // by a background pass that got there first. Not cancellable while it opens, and
                // released in `finally`, so a fast rotation still gives its hold back.
                val reopens by AppSession.reopens.collectAsStateWithLifecycle(minActiveState = Lifecycle.State.CREATED)
                val damaged by AppSession.damaged.collectAsStateWithLifecycle()
                val unopened by AppSession.unopened.collectAsStateWithLifecycle()
                val session by produceState<AppSession.Open?>(null, reopens) {
                    val opened = withContext(NonCancellable) { AppSession.acquire(applicationContext, devSeed) }
                    if (opened == null) return@produceState
                    AppSession.unpin()
                    try {
                        rust.attach(opened, scope)
                        deliverShareFailure(opened)
                        value = opened
                        opened.scope.launch { NotifyTaps.flush(opened.rooms, opened.screens, opened.notificationOwner) }
                        opened.scope.launch { Notify.drain(applicationContext) }
                        awaitCancellation()
                    } finally {
                        rust.detach()
                        AppSession.release()
                    }
                }
                val prompt = session?.effects?.vaultPrompt?.collectAsStateWithLifecycle()?.value
                // SLIDESHOW AND PHOTO EDITING use stage ground and light system-bar icons.
                // The ordinary photo viewer follows its page ground and the selected appearance.
                val onStage = rust.onStage()
                val barsHidden = PhotoViewerChrome.hidden
                val ground = if (barsHidden) Color.Black else rust.pageGround()
                val underStatusBar = rust.underStatusBar()
                val overPhotos = PhotoLibraryChrome.overPhotos
                val view = LocalView.current
                val darkScheme = centraidDark()
                SideEffect {
                    WindowCompat.getInsetsController(window, view).apply {
                        val light = !onStage && !darkScheme && !barsHidden
                        isAppearanceLightStatusBars = light && !(underStatusBar && overPhotos)
                        isAppearanceLightNavigationBars = light
                    }
                }
                val handoff = remember { LaunchHandoff(playing = stillOpening) }
                CompositionLocalProvider(LocalLaunchHandoff provides handoff, LocalWindowGround provides ground) {
                Box(Modifier.fillMaxSize()) {
                Box(
                    Modifier
                        .fillMaxSize()
                        // EVERY TEST TAG IS A RESOURCE ID (#1128, Q-1128-2), so Maestro's `id:`
                        // selectors see the Compose `testTag`s as they see iOS identifiers.
                        .semantics { testTagsAsResourceId = true }
                        .background(ground)
                        .windowInsetsPadding(
                            if (underStatusBar) {
                                WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal).union(WindowInsets.ime)
                            } else {
                                WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top)
                                    .union(WindowInsets.ime)
                            },
                        ),
                ) {
                    if (session != null) {
                        rust.Content(phoneDark = phoneDark, prompt = prompt)
                    } else if (damaged) {
                        Box(Modifier.navigationFootPadding()) { VaultDamagedScreen(onRestore = AppSession::reopenForRestore) }
                    } else if (unopened) {
                        Box(Modifier.navigationFootPadding()) {
                            VaultDamagedScreen(issue = VaultIssue.Unavailable, onRestore = AppSession::retryOpen)
                        }
                    }
                }
                val drawn = session != null && rust.firstRoomDrawn()
                LaunchOverlay(
                    handoff,
                    ready = VaultLoading.ended(drawn = drawn, problem = damaged || unopened || prompt != null),
                    hadVault = hadVault,
                )
                }
                }
            }
        }
    }

    /**
     * A PLACED DEMO VAULT (`mobile/scripts/demo-vault.sh`): every `<name>.sqlite3` asset lands as
     * `filesDir/<name>/vault.db`, one directory per vault, which is where the Rust shelf looks.
     * A vault is never founded in its place; an empty directory is the
     * ordinary first run. Off the main thread is not needed: it runs once, before the core opens.
     */
    private fun placeDemoVaults() {
        for (name in assets.list("")?.filter { it.endsWith(".sqlite3") }.orEmpty()) {
            val home = java.io.File(filesDir, name.substringBeforeLast('.'))
            val file = java.io.File(home, VAULT_FILE)
            if (file.exists()) continue
            runCatching {
                home.mkdirs()
                assets.open(name).use { source -> file.outputStream().use { sink -> source.copyTo(sink) } }
            }.onFailure { Log.w("Centraid", "could not place $name: ${it.message}") }
        }
    }

    private companion object {
        /** The launch extra a debug build reads its demo seed from. */
        const val DEV_SEED_EXTRA: String = "org.centraid.DEV_SEED"
        const val UI_TEST_RUN_EXTRA: String = "centraidUiTestRun"
        const val DEV_ROOM_EXTRA: String = "org.centraid.DEV_ROOM"
        const val DEV_EVENTS_EXTRA: String = "org.centraid.DEV_EVENTS"

        /** The launch extra a debug build reads the chat's device facts from (`ChatDeviceFacts.debugText`). */
        const val DEBUG_FACTS_EXTRA: String = "org.centraid.DEBUG_FACTS"

        /** Launch extras a debug build hands to the core's stand-in model (`CENTRAID_MOCK_MODEL`, its pace). */
        const val MOCK_MODEL_EXTRA: String = "org.centraid.MOCK_MODEL"
        const val MOCK_MODEL_PACE_EXTRA: String = "org.centraid.MOCK_MODEL_PACE_MS"

        /** `read` or `save`: a debug core refuses every one, so a page's failure can be looked at. */
        const val DEV_FAIL_EXTRA: String = "org.centraid.DEV_FAIL"

        /** One vault's file in its directory (`vault::files`). */
        const val VAULT_FILE: String = "vault.db"
    }

    private fun deliverShareFailure(open: AppSession.Open) {
        val incoming = intent ?: return
        val failed = incoming.getIntExtra(ShareInReceiverActivity.EXTRA_FAILED_ITEMS, 0)
        if (failed > 0) {
            open.rooms.tell(KitWords.shareInFailed(failed))
            incoming.removeExtra(ShareInReceiverActivity.EXTRA_FAILED_ITEMS)
            setIntent(incoming)
        }
    }
}
