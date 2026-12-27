package org.centraid.android.screens

import kotlinx.coroutines.flow.first
import centraid.core.v1.HomeEvent
import centraid.core.v1.WordsRestoreBytes
import centraid.core.v1.WordsEnterEvent
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.ui.platform.LocalConfiguration
import centraid.core.v1.BackupHomeRoute
import android.app.Activity
import android.view.MotionEvent
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.input.pointer.motionEventSpy
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.key
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.ui.Modifier
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import centraid.core.v1.StackEntry
import centraid.core.v1.NavEvent
import centraid.core.v1.NavPopped
import centraid.core.v1.NavPush
import centraid.core.v1.NavSelectTab
import centraid.core.v1.Room
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomEvent
import centraid.core.v1.RoomDismissed
import centraid.core.v1.Route
import centraid.core.v1.ScreenEvent
import centraid.core.v1.ViewState
import org.centraid.android.kit.BackupCheckScreen
import org.centraid.android.kit.HomeBand
import org.centraid.android.kit.HostScreenEffects
import androidx.compose.ui.graphics.Color
import org.centraid.android.kit.Surface
import org.centraid.android.kit.navigationFootPadding
import org.centraid.android.room.roomGround
import org.centraid.android.kit.TransferScreen
import org.centraid.android.room.KeepTime
import org.centraid.android.room.LocalNotice
import org.centraid.android.room.LocalRoomTyping
import org.centraid.android.room.RoomClient
import org.centraid.android.room.SaveTapGuard
import org.centraid.android.room.RoomTyping
import org.centraid.android.room.LocalRoomPhotoContentResolver
import org.centraid.android.room.LocalRoomPhotoGridStateHolder
import org.centraid.android.room.PhotoGridStateOwners
import org.centraid.android.room.RoomPhotoContentResolver
import org.centraid.android.room.drawsPoster
import org.centraid.android.room.RoomView
import org.centraid.android.room.drawsOver
import androidx.compose.ui.semantics.clearAndSetSemantics
import org.centraid.android.screens.backup.BackupHomeScreen
import org.centraid.android.screens.pairing.PairLaptopPage
import org.centraid.android.screens.words.VaultWordsScreen
import org.centraid.android.screens.words.WordsEnterPage
import org.centraid.android.screens.words.WordsShowScreen
import org.centraid.android.session.AppSession
import org.centraid.android.theme.centraidColor
import org.centraid.core.Screens
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

internal class RustRoot(private val lastAppearance: String) {
    private var session: AppSession.Open? = null
    private var scope: CoroutineScope? = null
    private var screens: Screens? by mutableStateOf(null)
    private var rooms: RoomClient? by mutableStateOf(null)

    fun attach(open: AppSession.Open, scope: CoroutineScope) {
        this.session = open
        this.scope = scope
        screens = open.screens
        rooms = open.rooms
        scope.launch {
            open.core.events.collect { event ->
                val bytes = event.restore_bytes ?: return@collect
                val runtime = screens ?: return@collect
                runtime.views.value.forEach { (instance, view) ->
                    if (view.words_enter != null) {
                        runtime.send(
                            instance,
                            ScreenEvent(
                                words_enter = WordsEnterEvent(
                                    restore_bytes = WordsRestoreBytes(done = bytes.done, total = bytes.total),
                                ),
                            ),
                        )
                    }
                }
            }
        }
        // A damaged vault was reopened to be restored: go straight to the restore entry, as iOS does.
        if (AppSession.restoreAsked.value) {
            AppSession.restoreAskTold()
            scope.launch {
                val runtime = screens ?: return@launch
                val home = runtime.navigation.first { nav ->
                    nav?.tabs?.firstOrNull { it.tab == TAB }?.entries?.isNotEmpty() == true
                }!!.tabs.first { it.tab == TAB }.entries.first().instance
                runtime.send(home, ScreenEvent(home = HomeEvent(restore = HomeEvent.RestorePressed())))
            }
        }
    }

    fun detach() {
        session = null
        screens = null
        rooms = null
    }

    private fun activeTab(): String {
        val nav = screens?.navigation?.value ?: return TAB
        return nav.selected_tab.takeIf { selected -> nav.tabs.any { it.tab == selected } } ?: TAB
    }

    fun push(route: Route) {
        // Backup is a band tab of its own; pushing it onto Home would lose the band.
        if (isBackupRoot(route)) {
            select(BACKUP_TAB)
            return
        }
        val runtime = screens ?: return
        val tab = activeTab()
        val entries = runtime.navigation.value?.tabs?.firstOrNull { it.tab == tab }?.entries.orEmpty()
        val finished = finishedOnTop(entries, runtime.views.value)
        scope?.launch {
            // Its own pop, coming later, would take the page above it along.
            if (finished != null) runtime.navigate(NavEvent(popped = NavPopped(tab = tab, instance = finished)))
            runtime.navigate(NavEvent(push = NavPush(tab = tab, route = route)))
        }
    }

    private fun pop(instance: Long) {
        val runtime = screens ?: return
        val tab = runtime.navigation.value?.tabs?.let { tabHolding(it, instance) } ?: return
        scope?.launch {
            runtime.navigate(NavEvent(popped = NavPopped(tab = tab.tab, instance = instance)))
        }
    }

    /** The rooms wait under Backup with whatever was in front, so Home also opens Home. */
    private fun press(tab: String) {
        if (tab == TAB) scope?.launch { rooms?.open(RoomClient.DEFAULT_TAB, root = true); select(TAB) } else select(tab)
    }

    private fun select(tab: String) {
        val runtime = screens ?: return
        scope?.launch {
            // Chat is a room, not a stack of the screen runtime, which refuses to select it.
            val chat = tab == RoomClient.CHAT_TAB
            runtime.navigate(NavEvent(select_tab = NavSelectTab(tab = if (chat) TAB else tab)))
            if (chat) rooms?.open(RoomClient.CHAT_TAB)
        }
    }

    @Composable
    fun dark(phoneDark: Boolean): Boolean {
        return when (rooms?.appearance?.collectAsStateWithLifecycle()?.value ?: lastAppearance) {
            RoomClient.APPEARANCE_DARK -> true
            RoomClient.APPEARANCE_LIGHT -> false
            else -> phoneDark
        }
    }

    /** The selected tab and its stack, with the page on top when the screen runtime draws it. */
    private class ScreenStack(val tab: String, val entries: List<StackEntry>, val page: ViewState?)

    @Composable
    private fun screenStack(runtime: Screens): ScreenStack {
        val navigation by runtime.navigation.collectAsStateWithLifecycle()
        val views by runtime.views.collectAsStateWithLifecycle()
        val tab = activeTab().let { selected -> if (navigation?.tabs.orEmpty().any { it.tab == selected }) selected else TAB }
        val entries = navigation?.tabs?.firstOrNull { it.tab == tab }?.entries.orEmpty()
        return ScreenStack(tab, entries, entries.lastOrNull()?.let { views[it.instance] }?.takeIf(::hasScreenView))
    }

    /**
     * The room in front. Null while a page of the screen runtime (Backup) covers the rooms: the room
     * left behind it keeps its state and must not decide how the window is drawn.
     */
    @Composable
    private fun roomInFront(roomClient: RoomClient): Room? {
        val tab by roomClient.activeTab.collectAsStateWithLifecycle()
        val shown by roomClient.tabs.collectAsStateWithLifecycle()
        val covered = screens?.let { screenStack(it).page != null } ?: false
        return if (covered) null else shown[tab]?.room
    }

    /** The photo library, whose grid runs under the status and navigation bars. */
    @Composable
    fun underStatusBar(): Boolean {
        val roomClient = rooms ?: return false
        val grid = roomInFront(roomClient)?.ready?.blocks?.firstOrNull()?.photo_grid ?: return false
        return grid.library && grid.viewer == null
    }

    /** Whether the active tab shows a room that is past loading: the launch mark glides into it. */
    @Composable
    fun firstRoomDrawn(): Boolean {
        val roomClient = rooms ?: return false
        val tab by roomClient.activeTab.collectAsStateWithLifecycle()
        val shown by roomClient.tabs.collectAsStateWithLifecycle()
        val room = shown[tab]?.room ?: return false
        return room.loading == null
    }

    @Composable
    fun onStage(): Boolean {
        val roomClient = rooms ?: return false
        return roomInFront(roomClient)?.kind == RoomKind.ROOM_KIND_STAGE
    }

    /** The ground behind the system bars: the stage's, else the page's. */
    @Composable
    fun pageGround(): Color {
        val roomClient = rooms ?: return Surface.page
        val room = roomInFront(roomClient) ?: return Surface.page
        return if (room.kind == RoomKind.ROOM_KIND_STAGE) centraidColor("stage") else roomGround()
    }

    @Composable
    fun Content(phoneDark: Boolean, prompt: org.centraid.android.session.ShellEffects.VaultPrompt? = null) {
        val runtime = screens
        val roomClient = rooms
        if (runtime == null) {
            Box(Modifier.fillMaxSize().background(centraidColor("bg")))
            return
        }
        Globals()
        if (prompt != null) {
            Box(Modifier.navigationFootPadding()) {
                org.centraid.android.screens.words.VaultDamagedScreen(prompt.issue, prompt.proceed, prompt.restoreCopy)
            }
            return
        }
        val navigation by runtime.navigation.collectAsStateWithLifecycle()
        val views by runtime.views.collectAsStateWithLifecycle()
        val places = rememberSaveableStateHolder()
        val stack = screenStack(runtime)
        val tab = stack.tab
        val entries = stack.entries
        val top = entries.lastOrNull()
        val root = entries.firstOrNull()

        val view = stack.page
        if (top == null || root == null || view == null) {
            if (roomClient != null) {
                // A page over the rooms takes them out of the composition; they come back scrolled as they were.
                places.SaveableStateProvider("rooms") { RoomHost(roomClient) }
            } else {
                Box(Modifier.fillMaxSize().background(Surface.page))
            }
            return
        }

        BackHandler(enabled = entries.size > 1) { pop(top.instance) }
        BackHandler(enabled = entries.size <= 1 && tab != TAB) { select(TAB) }

        if (top.instance == root.instance) {
            Column(Modifier.fillMaxSize().background(Surface.page).navigationFootPadding()) {
                Box(Modifier.weight(1f)) { Page(runtime, view, top.instance) }
                navigation?.band?.let { band -> HomeBand(band.tabs, ::press) }
            }
        } else if (top.route?.sheet == true) {
            val under = entries[entries.size - 2]
            val underView = views[under.instance]
            if (underView != null && hasScreenView(underView)) {
                CompositionLocalProvider(org.centraid.android.screens.backup.LocalUnderSheet provides true) {
                    Box(Modifier.navigationFootPadding()) { Page(runtime, underView, under.instance) }
                }
            }
            org.centraid.android.kit.SheetRoom(
                title = "",
                onDismiss = { pop(top.instance) },
                secure = view.words_show != null,
                expanded = true,
                scrolls = false,
                ground = Surface.page,
            ) {
                Box(Modifier.fillMaxWidth().height((LocalConfiguration.current.screenHeightDp * 0.85f).dp)) {
                    Page(runtime, view, top.instance)
                }
            }
        } else {
            Box(Modifier.navigationFootPadding()) { Page(runtime, view, top.instance) }
        }
    }

    @Composable
    private fun RoomHost(roomClient: RoomClient) {
        // Keep rendering room changes through ON_STOP so secure content is covered immediately.
        val tabs by roomClient.tabs.collectAsStateWithLifecycle(minActiveState = Lifecycle.State.CREATED)
        val active by roomClient.activeTab.collectAsStateWithLifecycle(minActiveState = Lifecycle.State.CREATED)
        val unders by roomClient.underSheets.collectAsStateWithLifecycle(minActiveState = Lifecycle.State.CREATED)
        val top = tabs[active]
        KeepTime(roomClient, top)
        val under = unders[active]?.takeIf { top?.room?.kind.drawsOver() }
        val shown = under ?: top
        val room = shown?.room
        if (shown == null || room == null) {
            Box(Modifier.fillMaxSize().background(Surface.page))
            return
        }
        val photoScopeKey = "${System.identityHashCode(roomClient)}:${shown.instance}:${room.key}"
        val photoGridStateHolder = rememberSaveableStateHolder()
        val photoGridOwners = remember { PhotoGridStateOwners() }
        LaunchedEffect(tabs, photoGridStateHolder) {
            tabs.values.forEach { roomShown ->
                photoGridOwners.apply(roomShown).forEach(photoGridStateHolder::removeState)
            }
        }
        if (room.ready?.blocks.orEmpty().any { it.photo_grid != null }) {
            LaunchedEffect(photoScopeKey, shown.tab, shown.instance, shown.depth) {
                photoGridOwners.register(photoScopeKey, shown.tab, shown.instance, shown.depth)
            }
        }
        val thumbnails = session?.effects?.photoThumbnails?.collectAsStateWithLifecycle()?.value
        val photoResolver = remember(roomClient, photoScopeKey, thumbnails, room.secure) {
            RoomPhotoContentResolver(
                scopeKey = photoScopeKey,
                thumbnails = thumbnails.takeUnless { room.secure },
                resolve = { refs -> roomClient.resolvePhotoPaths(photoScopeKey, refs, accepts = ::drawsPoster) },
                documentFile = roomClient::documentFile,
                coversResolver = { refs -> roomClient.resolvePhotoPaths(photoScopeKey, refs, accepts = ::drawsPoster, supersedes = false) },
                tileResolver = { refs -> roomClient.resolveTilePaths(photoScopeKey, refs) },
                resolveVideo = { ref -> roomClient.resolvePhotoVideoPath(photoScopeKey, ref) },
            )
        }
        DisposableEffect(roomClient, photoScopeKey) {
            roomClient.activatePhotoResolutionScope(photoScopeKey)
            onDispose { roomClient.clearPhotoResolutionScope(photoScopeKey) }
        }
        CompositionLocalProvider(
            LocalRoomPhotoContentResolver provides photoResolver,
            LocalRoomPhotoGridStateHolder provides photoGridStateHolder,
        ) {
            val notice by roomClient.notice.collectAsStateWithLifecycle()
            CompositionLocalProvider(LocalNotice provides notice.takeIf { under == null }) {
                if (under != null && top?.room?.kind == RoomKind.ROOM_KIND_DRAWER) {
                    Box(Modifier.clearAndSetSemantics {}) { RoomPresentation(roomClient, shown) }
                } else {
                    RoomPresentation(roomClient, shown)
                }
            }
            if (under != null && top != null) {
                CompositionLocalProvider(LocalRoomPhotoGridStateHolder provides null, LocalNotice provides notice) {
                    RoomPresentation(roomClient, top)
                }
            }
        }
    }

    @OptIn(ExperimentalComposeUiApi::class)
    @Composable
    private fun RoomPresentation(roomClient: RoomClient, shown: RoomShown) {
        val room = shown.room ?: return
        val saveTaps = remember(roomClient, shown.tab) { SaveTapGuard() }
        val input = LocalInputModeManager.current
        val doubleTapMillis = LocalViewConfiguration.current.doubleTapTimeoutMillis
        // A new note's key changes at its first autosave; remounting would drop the keyboard.
        val instance = shown.instance
        key(instance, if (room.kind == RoomKind.ROOM_KIND_EDITOR) "editor" else room.key) {
            val pending = remember { mutableStateMapOf<String, Unit>() }
            val track = room.search?.open_ == true || room.ready?.blocks?.firstOrNull()?.photo_grid != null
            val dispatch: (String) -> Unit = dispatch@ { selector ->
                val window = if (input.inputMode == InputMode.Touch) doubleTapMillis else 0L
                if (!saveTaps.accepts(shown, selector, window)) return@dispatch
                scope?.launch {
                    if (!track) {
                        roomClient.tap(instance, selector)
                    } else if (pending.put(selector, Unit) == null) {
                        try {
                            roomClient.tap(instance, selector)
                        } finally {
                            pending.remove(selector)
                        }
                    }
                }
            }
            val typing = remember {
                RoomTyping { selector, field, seq -> scope?.launch { roomClient.tap(instance, selector, field, seq) } }
            }
            val touches = remember(saveTaps, room.kind) {
                when (room.kind) {
                    RoomKind.ROOM_KIND_EDITOR, RoomKind.ROOM_KIND_PUSHED_PAGE -> Modifier.motionEventSpy { event ->
                        if (event.actionMasked == MotionEvent.ACTION_UP) saveTaps.released(event.downTime, event.eventTime)
                    }
                    else -> Modifier
                }
            }
            CompositionLocalProvider(LocalRoomTyping provides typing) {
              Box(touches) {
                RoomView(
                    room = room,
                    onTap = dispatch,
                    onChange = { change -> scope?.launch { roomClient.change(instance, change) } },
                    onScrolled = { anchor, fraction -> scope?.launch { roomClient.scrolled(instance, anchor, fraction) } },
                    onCanvas = { event -> scope?.launch { roomClient.canvas(instance, event) } },
                    onDismissed = {
                        scope?.launch { roomClient.send(instance, RoomEvent(dismissed = RoomDismissed())) }
                    },
                )
                if (pending.isNotEmpty()) {
                    var visible by remember { mutableStateOf(false) }
                    LaunchedEffect(Unit) {
                        kotlinx.coroutines.delay(150)
                        visible = true
                    }
                    if (visible) {
                        LinearProgressIndicator(
                            modifier = Modifier.fillMaxWidth().height(2.dp),
                            color = Surface.ink,
                            trackColor = Surface.fill,
                        )
                    }
                }
              }
            }
        }
    }

    @Composable
    private fun Globals() {
        val open = session ?: return
        HostScreenEffects(open, ::push)
        val lifecycleOwner = LocalLifecycleOwner.current
        DisposableEffect(lifecycleOwner, open) {
            val observer = LifecycleEventObserver { _, event ->
                when (event) {
                    Lifecycle.Event.ON_START -> open.foreground()
                    Lifecycle.Event.ON_STOP -> if (shouldBackgroundOnStop(lifecycleOwner)) {
                        open.leaving()
                    }
                    else -> Unit
                }
            }
            lifecycleOwner.lifecycle.addObserver(observer)
            onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
        }
    }

    private fun hasScreenView(view: ViewState): Boolean =
        view.transfer != null ||
            view.backup_home != null ||
            view.backup_check != null ||
            view.words_make != null ||
            view.words_enter != null ||
            view.words_show != null ||
            view.pair_laptop != null

    @Composable
    private fun Page(runtime: Screens, view: centraid.core.v1.ViewState, instance: Long) {
        val send: (ScreenEvent) -> Unit = { event -> scope?.launch { runtime.send(instance, event) } }
        val open: (Route) -> Unit = ::push
        val back: () -> Unit = { pop(instance) }
        when {
            view.transfer != null -> TransferScreen(
                view = view.transfer!!,
                onEvent = { send(ScreenEvent(transfer = it)) },
                onBack = back,
            )
            view.backup_home != null -> BackupHomeScreen(
                state = view.backup_home!!,
                onEvent = { send(ScreenEvent(backup_home = it)) },
                onOpen = open,
                onBack = back,
            )
            view.backup_check != null -> BackupCheckScreen(
                state = view.backup_check!!,
                onEvent = { send(ScreenEvent(backup_check = it)) },
                onBack = back,
            )
            view.words_make != null -> VaultWordsScreen(
                state = view.words_make!!,
                onEvent = { send(ScreenEvent(words_make = it)) },
                onDone = back,
            )
            view.words_enter != null -> WordsEnterPage(
                state = view.words_enter!!,
                onEvent = { send(ScreenEvent(words_enter = it)) },
                onDone = back,
            )
            view.words_show != null -> WordsShowScreen(
                state = view.words_show!!,
                onEvent = { send(ScreenEvent(words_show = it)) },
                onDone = { pop(instance) },
            )
            view.pair_laptop != null -> PairLaptopPage(
                state = view.pair_laptop!!,
                onEvent = { send(ScreenEvent(pair_laptop = it)) },
                onDone = back,
            )
        }
    }

    private companion object {
        const val TAB = "home"
        const val BACKUP_TAB = "backup"
    }
}

internal fun shouldBackgroundOnStop(owner: androidx.lifecycle.LifecycleOwner): Boolean =
    (owner as? Activity)?.isChangingConfigurations != true

internal fun tabHolding(tabs: List<centraid.core.v1.TabStack>, instance: Long): centraid.core.v1.TabStack? =
    tabs.firstOrNull { tab -> tab.entries.any { it.instance == instance } }

internal fun finishedOnTop(entries: List<StackEntry>, views: Map<Long, ViewState>): Long? =
    entries.lastOrNull()?.instance?.takeIf { instance ->
        val view = views[instance]
        view?.words_enter?.finished == true ||
            view?.words_make?.finished == true ||
            view?.words_show?.finished == true ||
            view?.pair_laptop?.finished == true
    }

internal fun isBackupRoot(route: Route): Boolean = route.backup_home == BackupHomeRoute()
