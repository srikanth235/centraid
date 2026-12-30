package org.centraid.android.session

import android.content.Context
import centraid.core.v1.Room
import org.centraid.android.kit.DevOwner
import org.centraid.android.room.isWall
import org.centraid.android.kit.OwnerPrompt
import org.centraid.android.kit.DocumentTextIndex
import android.database.ContentObserver
import android.os.Handler
import android.provider.Settings
import android.os.Build
import android.os.Looper
import android.text.format.DateFormat
import android.util.Log
import android.Manifest
import org.centraid.android.backup.LinkFacts
import org.centraid.android.notify.Notify
import org.centraid.android.notify.NotifyOwner
import org.centraid.android.glance.GlanceSnapshot
import org.centraid.android.glance.GlanceWidgets
import org.centraid.android.glance.MemberWidgets
import org.centraid.android.glance.HealthSnapshot
import org.centraid.android.glance.HealthWidget
import org.centraid.android.room.RoomClient
import org.centraid.android.share.ShareInboxWriter
import org.centraid.android.theme.LastAppearance
import org.centraid.core.CentraidCore
import centraid.core.v1.DeviceGet
import centraid.core.v1.DeviceRequest
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomShown
import org.centraid.core.CoreConfiguration
import org.centraid.core.CoreFailure
import org.centraid.core.CoreOutcome
import org.centraid.core.Screens
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * THE PROCESS'S ONE CORE AND ITS SCREEN RUNTIME, WHOEVER ARRIVES FIRST (#1080; #1135).
 *
 * The shell opens ONE core over a directory, `filesDir` (`{"shelf": dir}`, `CoreConfig::fronting`):
 * the front holds no vault, and the Rust shelf (`crates/screens/src/vault`) opens every vault
 * under it, keys each from the phone's secrets, rests, wakes, founds and forgets them, and sends
 * every request about a vault to the vault in front. There is one [Screens] over it, so every
 * effect is performed exactly once, by [ShellEffects], whether an activity is up or a WorkManager
 * window woke the process with none ([org.centraid.android.backup.PassHost]).
 *
 * ## Counted, and ordered
 *
 * [acquire] and [release] pair: the activity holds the session for its life and a background pass
 * for one run. Both run on one thread, in the order asked, under one lock, so a rotation's release
 * lands before the new activity's acquire and the last holder's close finishes before anybody
 * opens again. Two sessions would be two openers of the directory, and the second is refused.
 *
 * `CentraidApplication` opens nothing: a Share, Autofill or Widget process that shares the
 * application class is never an opener.
 */
internal object AppSession {
    sealed interface Presence {
        data object Front : Presence
        data object HandedOff : Presence
        data class Back(val ownerCheckEffectId: Long = 0L) : Presence {
            val delivered = if (ownerCheckEffectId != 0L) CompletableDeferred<Unit>() else null
        }
    }

    fun onStop(room: Room?, passcode: OwnerPrompt.Passcode?): Presence =
        if (passcode?.effectId == 0L && room?.secure == true && room.isWall) {
            Presence.HandedOff
        } else {
            Presence.Back(passcode?.effectId ?: 0L).also { passcode?.stop = it.delivered }
        }

    /** A hand-off to the system's passcode screen leaves the rooms alone: the locked page's request is live. */
    class PresenceSteps(
        private val leave: suspend (rooms: Boolean, ownerCheckEffectId: Long) -> Unit,
        private val comeBack: suspend (rooms: Boolean) -> Unit,
    ) {
        private var at: Presence? = null

        suspend fun move(to: Presence) {
            val from = at
            if (from is Presence.Back && to == Presence.HandedOff) return
            if (from != to) {
                when (to) {
                    Presence.Front -> comeBack(from != Presence.HandedOff)
                    Presence.HandedOff -> leave(false, 0L)
                    is Presence.Back -> leave(true, to.ownerCheckEffectId)
                }
            }
            if (to is Presence.Back) to.delivered?.complete(Unit)
            at = to
        }
    }

    /** One open session: the front core, the runtime over it and the shell's performers. */
    class Open(
        val core: CentraidCore,
        val screens: Screens,
        val rooms: RoomClient,
        val scope: CoroutineScope,
        val effects: ShellEffects,
        private val context: Context,
    ) {
        /** Prompt rendezvous survive Activity/Compose recreation while this session stays pinned. */
        val uiAsks = UiEffectAsks()
        val notificationOwner = NotifyOwner {
            Notify.launched(context, core) { effects.ui?.ask(Manifest.permission.POST_NOTIFICATIONS) }
        }
        private val presenceChanges = Channel<Presence>(Channel.UNLIMITED)
        private val presence = PresenceSteps(::leave, ::comeBack)

        init {
            scope.launch {
                for (next in presenceChanges) presence.move(next)
            }
        }

        val activeVaultOwnerId: String get() = notificationOwner.current

        suspend fun environment() = AppSession.environment(context, screens)

        fun drainShareInbox() = rooms.requestShareInboxDrain(ShareInboxWriter.inboxDir(context))

        /** The core opens before its vault does, and refuses a press until then. */
        suspend fun replayPresses() {
            notificationOwner.awaitOwner()
            Notify.replayPresses(context, core)
        }

        private val widgetLock = Mutex()

        suspend fun refreshWidgets(refreshNotifications: Boolean) = widgetLock.withLock {
            val owner = if (refreshNotifications) notificationOwner.refresh() else activeVaultOwnerId
            val validOwner = owner.takeIf(String::isNotEmpty)
            GlanceSnapshot.store(context, currentDeviceValue(GlanceSnapshot.KEY, validOwner))
            HealthSnapshot.store(context, currentDeviceValue(HealthSnapshot.KEY, validOwner))
            GlanceWidgets.reload(context)
            HealthWidget.reload(context)
            if (owner.isNotEmpty() || notificationOwner.none) MemberWidgets.update(context, this, owner)
        }

        private suspend fun currentDeviceValue(key: String, owner: String?): String? {
            if (owner == null) return null
            val outcome = core.call(
                Envelope(
                    request_id = 0,
                    request = Request(device = DeviceRequest(get_ = DeviceGet(key = key))),
                ),
            )
            val value = when (outcome) {
                is CoreOutcome.Answered -> outcome.value.response?.device?.takeIf { it.found }?.value_
                is CoreOutcome.Failed -> null
            } ?: return null
            return runCatching {
                value.takeIf { JSONObject(it).optString("owner_vault_id") == owner }
            }.getOrNull()
        }

        suspend fun unloadAssistModel() {
            core.call(
                Envelope(
                    request_id = 0,
                    request = Request(
                        assist = centraid.core.v1.AssistRequest(
                            unload = centraid.core.v1.AssistUnloadRequest(),
                        ),
                    ),
                ),
            )
        }

        fun leaving() {
            uiAsks.preview.setBackground(true)
            val room = rooms.tabs.value[rooms.activeTab.value]?.room
            val next = onStop(room, OwnerPrompt.passcode)
            if (next != Presence.HandedOff) rooms.coverSecureRoomsImmediately()
            presenceChanges.trySend(next)
        }

        fun foreground() {
            uiAsks.preview.setBackground(false)
            presenceChanges.trySend(Presence.Front)
        }

        private suspend fun comeBack(withRooms: Boolean) {
            effects.resetThumbnails(true)
            effects.shareReturned()
            effects.observeStoreAccess()
            if (withRooms) rooms.foreground()
            AppSession.environment(context, screens)
            drainShareInbox()
            refreshWidgets(refreshNotifications = true)
            screens.lifecycle(foreground = true)
        }

        private suspend fun leave(withRooms: Boolean, ownerCheckEffectId: Long) {
            effects.backgrounded()
            if (withRooms) rooms.background()
            unloadAssistModel()
            screens.lifecycle(foreground = false, ownerCheckEffectId = ownerCheckEffectId)
        }
    }

    private val serial = Executors.newSingleThreadExecutor { work ->
        Thread(work, "centraid-session").apply { isDaemon = true }
    }.asCoroutineDispatcher()
    private val serialScope = CoroutineScope(SupervisorJob() + serial)
    private val lock = Mutex()
    private var holders = 0

    private val state = MutableStateFlow<Open?>(null)

    /** The open session, or null: what composition draws from. Never opens. */
    val current: StateFlow<Open?> = state.asStateFlow()

    private val damagedFlag = MutableStateFlow(false)

    /**
     * The vault file is damaged (`CENTRAID_VAULT_DAMAGED` at open): no core exists, so composition
     * draws `VaultDamagedScreen` in place of bare paper. Set by the open that failed; a later
     * successful open clears it.
     */
    val damaged: StateFlow<Boolean> = damagedFlag.asStateFlow()

    private val unopenedFlag = MutableStateFlow(false)

    /** The core did not open for any reason but damage: composition says so and offers to try again. */
    val unopened: StateFlow<Boolean> = unopenedFlag.asStateFlow()

    fun retryOpen() {
        unopenedFlag.value = false
        reopenCount.value += 1
    }

    private val reopenCount = MutableStateFlow(0)

    /** Bumped by [reopenForRestore]; the activity opens again each time it moves. */
    val reopens: StateFlow<Int> = reopenCount.asStateFlow()

    @Volatile private var restoreDamagedNext = false

    private val restoreAskedFlag = MutableStateFlow(false)

    /** A restore reopen succeeded and Home has yet to be told to enter the restore entry. */
    val restoreAsked: StateFlow<Boolean> = restoreAskedFlag.asStateFlow()

    /** Home was told; the ask is spent. */
    fun restoreAskTold() {
        restoreAskedFlag.value = false
    }

    /**
     * REOPEN FOR RESTORE: the single place the core's `restoreDamaged` key is sent. The damaged
     * screen's button calls it; the activity opens again over the same path with the key, and on
     * success Home enters the Rust restore entry. If the open fails again the damaged screen stays.
     */
    fun reopenForRestore() {
        restoreDamagedNext = true
        reopenCount.value += 1
    }

    /** A debug build's UI test run ([UiTestShelf]), set before the first open. */
    @Volatile
    var uiTestRun: String? = null

    /** Debug builds only: a room key to open at launch, from the `org.centraid.DEV_ROOM` extra. */
    var devRoom: String? = null

    /** Debug builds only: control ids tapped in order once [devRoom] is open, from the `org.centraid.DEV_EVENTS` extra. */
    var devEvents: List<String> = emptyList()

    /** Debug builds only: `shell:more` or `shell:filter`, taken by the control the shell draws itself, which runs the code a tap on it runs. */
    val devShell = MutableStateFlow<String?>(null)

    private suspend fun launchDevRoom(rooms: RoomClient, key: String) {
        if (key != "home") rooms.open(key)
        awaitPresentedState(rooms)
        if (key != "home" && homeShown(rooms)) android.util.Log.i("CentraidDev", "refused")
        for (id in devEvents) {
            if (id.startsWith("shell:")) {
                devShell.value = id
                devShell.first { it == null }
                continue
            }
            if (id.startsWith("say:")) {
                say(rooms, id.removePrefix("say:"))
                continue
            }
            val target = rooms.tabs.value[rooms.activeTab.value] ?: break
            rooms.tap(target.instance, id.trimStart('#'))
            awaitPresentedState(rooms)
        }
        android.util.Log.i("CentraidDev", "ready")
    }

    /**
     * `say:What is due?` asks Chat a question and waits for the whole answer. The room can still be settling
     * just after a launch, so a question the thread does not show is sent again.
     */
    private suspend fun say(rooms: RoomClient, question: String) {
        fun thread(shown: Map<String, RoomShown>): RoomChatThread? =
            shown[rooms.activeTab.value]?.room?.ready?.blocks?.firstNotNullOfOrNull { it.chat_thread }
        fun asked(): Int = thread(rooms.tabs.value)?.messages.orEmpty().size
        val before = asked()
        repeat(20) {
            if (asked() > before) return@repeat
            val shown = rooms.tabs.first { thread(it)?.composer?.enabled == true }
            val instance = shown[rooms.activeTab.value]?.instance ?: return
            val composer = thread(shown)?.composer ?: return
            val seq = (composer.draft?.accepted_seq ?: 0L) + 1
            rooms.change(instance, RoomChange(selector_id = composer.text_selector_id, seq = seq, text = question))
            rooms.tap(instance, composer.send_selector_id, composer.text_selector_id, seq + 1)
        }
        rooms.tabs.first { shown ->
            thread(shown)?.let { it.composer?.streaming != true && it.messages.lastOrNull()?.mine == false } == true
        }
    }

    private fun homeShown(rooms: RoomClient): Boolean {
        val key = rooms.tabs.value[rooms.activeTab.value]?.room?.key
        return key == "home" || key == "welcome"
    }

    private suspend fun awaitPresentedState(rooms: RoomClient) {
        rooms.tabs.first { tabs -> tabs[rooms.activeTab.value]?.room?.let { it.loading == null } == true }
    }

    /**
     * The session, opened on first use; null when the core would not open (said in the log, and
     * the screen stays on its ground).
     */
    suspend fun acquire(context: Context): Open? = withContext(serial) {
        lock.withLock {
            val open = state.value ?: open(context.applicationContext)?.also { state.value = it }
            if (open != null) holders += 1
            open
        }
    }

    private var pinned = false

    /**
     * A ROTATION IS NOT A LEAVING. The activity is destroyed and made again, and the old composition's
     * [release] (queued by its disposal) could reach the lock before the new one's [acquire], so the
     * last holder closed the core and the new activity opened a fresh one: the member came back to
     * Home, their place and a typed search gone. The old activity pins the session from `onDestroy`,
     * before its composition is disposed (both are queued, in order, on the one executor), and the new
     * one [unpin]s once it holds the session itself.
     */
    fun pinForRecreation() {
        serialScope.launch {
            lock.withLock {
                if (state.value != null && !pinned) {
                    pinned = true
                    holders += 1
                }
            }
        }
    }

    /** The recreated activity holds the session; give the pin back. */
    fun unpin() {
        serialScope.launch {
            lock.withLock {
                if (pinned) {
                    pinned = false
                    releaseLocked()
                }
            }
        }
    }

    /** Let go; queued behind everything asked before it. The last holder closes the core. */
    fun release() {
        serialScope.launch { lock.withLock { releaseLocked() } }
    }

    private fun releaseLocked() {
        holders = (holders - 1).coerceAtLeast(0)
        if (holders == 0) {
            val going = state.value
            state.value = null
            going?.let {
                it.effects.close()
                it.scope.cancel()
                it.core.close()
            }
        }
    }

    /** Hold the session for [block], and let go on every path. Null when no core opens. */
    suspend fun <T> use(context: Context, block: suspend (Open) -> T): T? {
        val open = acquire(context) ?: return null
        try {
            return block(open)
        } finally {
            release()
        }
    }

    /**
     * The locale, the zone and the platform, whether MediaStore deletes behind the system's own
     * confirmation (`createDeleteRequest`, API 30 and up): Rust offers Free up space only then; and
     * the phone's 12 or 24 hour setting, which Rust words every time by.
     */
    suspend fun environment(context: Context, screens: Screens) {
        screens.environment(
            Locale.getDefault().toLanguageTag(),
            TimeZone.getDefault().id,
            libraryDeletes = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R,
            hourCycle12 = !DateFormat.is24HourFormat(context),
        )
    }

    /** The phone's 12 or 24 hour switch while the app is open: Rust is told again, and words every time anew. */
    private fun watchClockSetting(context: Context, screens: Screens, scope: CoroutineScope) {
        val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                scope.launch { environment(context, screens) }
            }
        }
        val resolver = context.contentResolver
        resolver.registerContentObserver(Settings.System.getUriFor(Settings.System.TIME_12_24), false, observer)
        scope.coroutineContext[Job]?.invokeOnCompletion { resolver.unregisterContentObserver(observer) }
    }

    /** The vault did not open: nothing saved from it stays on the Home Screen as if it were current. */
    fun vaultUnread(context: Context) {
        GlanceSnapshot.store(context, null)
        HealthSnapshot.store(context, null)
        GlanceWidgets.reload(context)
        HealthWidget.reload(context)
        MemberWidgets.unopened(context)
    }

    private suspend fun open(context: Context): Open? {
        val restoring = restoreDamagedNext
        restoreDamagedNext = false
        val shelf = uiTestRun?.let { UiTestShelf.of(context.filesDir, context.cacheDir, it) } ?: context.filesDir
        val configuration = CoreConfiguration.shelf(
            shelf.absolutePath,
            DevOwner.seed,
            restoreDamaged = restoring,
        )
        val core = when (
            val opened = CentraidCore.open(
                configuration,
                Dispatchers.IO,
                // THE UI THREAD'S NAME, NOT THE CALLER'S: `centraid_open` asserts it is not on it.
                Looper.getMainLooper().thread.name,
            )
        ) {
            is CoreOutcome.Answered -> opened.value
            is CoreOutcome.Failed -> {
                Log.w("Centraid", "the core did not open: ${opened.failure}")
                damagedFlag.value = opened.failure is CoreFailure.VaultDamaged
                unopenedFlag.value = opened.failure !is CoreFailure.VaultDamaged
                vaultUnread(context)
                return null
            }
        }
        damagedFlag.value = false
        unopenedFlag.value = false
        if (restoring) restoreAskedFlag.value = true
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        core.startReader()
        val screens = Screens(core, scope)
        screens.attach()
        val rooms = RoomClient(core, scope, LastAppearance.read(context)) { uri ->
            org.centraid.android.kit.mediaOpens(context.contentResolver, uri)
        }
        rooms.canPinWidget = { MemberWidgets.canPin(context) }
        scope.launch { rooms.appearance.collect { LastAppearance.keep(context, it) } }
        rooms.attach()
        val effects = ShellEffects(context, core, screens, scope)
        rooms.shellEffectPerformer = effects::performShell
        rooms.followReadPerformer = effects::performFollow
        rooms.followPassAccepted = effects::followAccepted
        if (restoring) effects.forgetRollScan()
        val modelsDir = org.centraid.android.kit.ChatModelStore.directory(context).path
        val cacheDir = org.centraid.android.kit.ChatModelStore.cacheDirectory(context).path
        org.centraid.android.kit.ModelFileTransfer.onProgress = { transfer, done, waiting ->
            scope.launch { rooms.reportDownloadProgress(transfer.file_name, done, transfer.bytes, waiting) }
        }
        val chatFacts = org.centraid.android.kit.ChatDeviceFacts(context.applicationContext, scope) { facts, reduceMotion ->
            rooms.reportDeviceFacts(facts, reduceMotion, modelsDir, cacheDir) is CoreOutcome.Answered
        }
        scope.launch { OwnerPrompt.resumed.collect { if (it) chatFacts.refresh() } }
        rooms.onChatRoomShown = { chatFacts.refresh(force = true) }
        scope.coroutineContext[kotlinx.coroutines.Job]?.invokeOnCompletion {
            effects.resetThumbnails(false)
            chatFacts.stop()
        }
        val open = Open(core, screens, rooms, scope, effects, context.applicationContext)
        val documentText = DocumentTextIndex(context.applicationContext, core)
        scope.launch { documentText.run(OwnerPrompt.resumed) }
        effects.start()
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.collect { event ->
                event.notify?.let { schedule ->
                    if (schedule.owner_vault_id == open.activeVaultOwnerId) {
                        Notify.applyAndReport(context, core, schedule) {
                            effects.ui?.ask(Manifest.permission.POST_NOTIFICATIONS)
                        }
                    }
                }
                val changed = event.change?.table
                if (changed == "document" || changed == "vault" || changed == "shelf") {
                    documentText.refresh(changed != "document")
                }
                when (changed) {
                    "widget.snapshots" -> open.refreshWidgets(refreshNotifications = false)
                    "vault", "shelf" -> {
                        effects.resetThumbnails()
                        open.refreshWidgets(refreshNotifications = true)
                    }
                }
            }
        }
        // The event stream has no replay. Attach its session consumers before the first read.
        core.startReader()
        chatFacts.start()
        environment(context, screens)
        watchClockSetting(context, screens, scope)
        screens.start()
        LinkFacts.start(context, screens)
        scope.launch {
            rooms.loadAppearance()
            rooms.open(RoomClient.DEFAULT_TAB, tab = RoomClient.DEFAULT_TAB, root = true)
            devRoom?.let { key -> launch { launchDevRoom(rooms, key) } }
            open.drainShareInbox()
            open.refreshWidgets(refreshNotifications = true)
            open.replayPresses()
        }
        return open
    }
}
