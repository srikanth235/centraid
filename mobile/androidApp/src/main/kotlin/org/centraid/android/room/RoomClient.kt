package org.centraid.android.room

import okio.ByteString.Companion.decodeHex
import android.os.Build
import android.util.Log
import centraid.core.v1.DeviceGet
import centraid.core.v1.DeviceRequest
import centraid.core.v1.ContentRef
import centraid.core.v1.ContentSource
import centraid.core.v1.ContentUrlRequest
import centraid.core.v1.Event
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomEvent
import centraid.core.v1.RoomOpen
import centraid.core.v1.RoomLifecycle
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMinute
import centraid.core.v1.RoomLoading
import centraid.core.v1.Room
import centraid.core.v1.RoomRequest
import centraid.core.v1.RoomPhotoRendering
import centraid.core.v1.RoomScrolled
import centraid.core.v1.RoomSend
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomStatusLine
import centraid.core.v1.RoomTap
import centraid.core.v1.RoomTransition
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellRenderEdit
import centraid.core.v1.FollowRequest
import centraid.core.v1.ShareInRequest
import centraid.core.v1.ShareInResponse
import org.centraid.android.kit.EffectReason
import org.centraid.android.kit.searchesPdfPages
import org.centraid.android.session.PendingFolderGrant
import org.centraid.android.kit.PhotoEditJobs
import org.centraid.android.session.RoomShellEffectPerformer
import org.centraid.android.share.ShareInboxWriter
import org.centraid.core.CentraidCore
import org.centraid.core.CoreOutcome
import org.centraid.core.ShellEffectAnswers
import org.centraid.design.KitWords
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.time.ZoneId
import java.io.File
import java.util.LinkedHashSet
import java.util.LinkedHashMap
import java.util.concurrent.atomic.AtomicLong

internal class RoomClient internal constructor(
    private val eventStream: Flow<Event>?,
    private val callCore: suspend (Envelope) -> CoreOutcome<Envelope>,
    private val scope: CoroutineScope,
    lastAppearance: String = APPEARANCE_SYSTEM,
    private val libraryOpens: (String) -> Boolean = { true },
) {
    constructor(core: CentraidCore, scope: CoroutineScope, lastAppearance: String, libraryOpens: (String) -> Boolean) :
        this(core.events, { core.call(it) }, scope, lastAppearance, libraryOpens)

    internal constructor(
        callCore: suspend (Envelope) -> CoreOutcome<Envelope>,
        scope: CoroutineScope,
        libraryOpens: (String) -> Boolean = { true },
    ) : this(null, callCore, scope, libraryOpens = libraryOpens)
    private val sendLock = Mutex()
    private val secureCacheLock = Any()
    private val effectClaimLock = Any()
    private val photoResolutionLock = Any()
    private val activePhotoResolutionScopes = mutableMapOf<String, PhotoResolutionState>()
    private var nextPhotoScopeRevision = 0L
    private val claimedRoomEffects = LinkedHashSet<Pair<Long, Long>>()
    private val claimedGlobalControls = LinkedHashSet<Long>()
    /** Per-instance revision fences reject delayed secure snapshots after their tab was covered. */
    private val secureRevisionFloors = LinkedHashMap<Long, Long>()
    /** Invalidates a pending native owner prompt before its cancelled callback can reach Core. */
    private val ownerPromptCancellationRevision = AtomicLong(0)
    private val byTab = MutableStateFlow<Map<String, RoomShown>>(emptyMap())
    private val underByTab = MutableStateFlow<Map<String, RoomShown>>(emptyMap())
    /** The Chat room last shown on a tab: what the list of chats is drawn over after a page pushed on it is closed. */
    private val chatBelow = mutableMapOf<String, RoomShown>()
    private val selectedTab = MutableStateFlow(DEFAULT_TAB)
    private val appearanceState = MutableStateFlow(lastAppearance)
    private val noticeState = MutableStateFlow<RoomStatusLine?>(null)
    private val pickingState = MutableStateFlow<Long?>(null)
    private val noticeSeq = AtomicLong(0)
    @Volatile private var backgrounded = false
    /** Secure snapshots older than this epoch must never re-enter the rendered cache. */
    @Volatile private var minimumSecureEpoch = 0L
    /** A chat room arrived that was not shown before: the facts it decides its phase from go again. */
    @Volatile var onChatRoomShown: (() -> Unit)? = null
    private val chatRoomsShown = java.util.concurrent.ConcurrentHashMap.newKeySet<Long>()
    @Volatile var canPinWidget: () -> Boolean = { false }
    @Volatile var shellEffectPerformer: (suspend (ShellEffect) -> ShellEffectResult)? = null
    @Volatile var followReadPerformer: (suspend (ShellEffect, PendingFolderGrant) -> FollowRequest)? = null
    @Volatile var followPassAccepted: ((FollowRequest) -> Unit)? = null
    private val roomEffectDispatcher = RoomShellEffectPerformer(::performShellEffect)

    /** A second client of the same core, drawing one tab: what the core says of the rest goes to the app's own. */
    private var only: Pair<String, (RoomShown) -> Unit>? = null

    fun showsOnly(tab: String, others: (RoomShown) -> Unit) {
        only = tab to others
    }

    fun hear(shown: RoomShown) = applyShown(shown)

    val tabs: StateFlow<Map<String, RoomShown>> = byTab.asStateFlow()
    val underSheets: StateFlow<Map<String, RoomShown>> = underByTab.asStateFlow()
    val activeTab: StateFlow<String> = selectedTab.asStateFlow()

    fun showsWall(): Boolean = byTab.value[selectedTab.value]?.room?.isWall == true
    val appearance: StateFlow<String> = appearanceState.asStateFlow()
    /** The room whose photo picker is up, until the core has its answer. */
    val picking: StateFlow<Long?> = pickingState.asStateFlow()

    /**
     * What the member's own act came to when no room could say it. Work the phone does by itself never lands
     * here: it is logged, and the app that owns it says how it stands.
     */
    val notice: StateFlow<RoomStatusLine?> = noticeState.asStateFlow()

    fun attach(): Job {
        val events = eventStream ?: return scope.launch {}
        return scope.launch(start = CoroutineStart.UNDISPATCHED) {
            events.collect { event ->
                event.room?.let(::applyShown)
                event.effect?.let(::performCoreEffect)
                if (event.change?.table == "appearance" || event.change?.table == "shelf") loadAppearance()
            }
        }
    }

    suspend fun loadAppearance() {
        val outcome = callCore(
            Envelope(
                request_id = 0,
                request = Request(
                    device = DeviceRequest(get_ = DeviceGet(key = APPEARANCE_KEY)),
                ),
            ),
        )
        val response = (outcome as? CoreOutcome.Answered)?.value?.response?.device ?: return
        appearanceState.value = appearanceValue(response.found, response.value_)
    }

    suspend fun open(key: String, tab: String = DEFAULT_TAB, root: Boolean = false): CoreOutcome<Unit> =
        sendLock.withLock {
            val outcome = callCore(
                Envelope(
                    request_id = 0,
                    request = Request(
                        room = RoomRequest(
                            open_ = RoomOpen(
                                key = key,
                                tab = tab,
                                root = root,
                                platform = PLATFORM,
                                can_pin_widget = canPinWidget(),
                                wallpaper_colors = Build.VERSION.SDK_INT >= 31,
                                time_zone = ZoneId.systemDefault().id,
                                photo_delete_supported = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R,
                                biometry = biometry,
                                first_weekday = firstWeekday(),
                                currency = regionCurrency(),
                                no_camera = noCamera,
                                no_pdf_search = !searchesPdfPages(),
                                pickers_leave = true,
                                cannot_open = cannotOpen,
                            ),
                        ),
                    ),
                ),
            )
            applyAct(outcome, asker = null)
        }

    suspend fun send(instance: Long, event: RoomEvent): CoreOutcome<Unit> =
        sendLock.withLock {
            val outcome = callCore(
                Envelope(
                    request_id = 0,
                    request = Request(
                        room = RoomRequest(send = RoomSend(instance = instance, event = event)),
                    ),
                ),
            )
            if (event.scrolled != null) applyResponse(outcome, asker = instance) else applyAct(outcome, asker = instance)
        }

    /** What the phone says of itself, for Chat's model plan; sent at launch and on every change. */
    suspend fun reportDeviceFacts(
        facts: centraid.core.v1.AssistFacts,
        reduceMotion: Boolean,
        modelsDir: String,
        cacheDir: String,
    ): CoreOutcome<Unit> =
        sendRequest(
            RoomRequest(
                facts = centraid.core.v1.RoomDeviceFacts(
                    facts = facts, models_dir = modelsDir, cache_dir = cacheDir, reduce_motion = reduceMotion,
                ),
            ),
        )

    private val lastProgress = java.util.concurrent.ConcurrentHashMap<String, Pair<Long, Boolean>>()

    /** How far a model transfer has come, at most once per tenth of a percent. */
    suspend fun reportDownloadProgress(fileName: String, done: Long, total: Long, waiting: Boolean): CoreOutcome<Unit> {
        val permille = if (total <= 0L) 0L else (done * 1000L / total).coerceAtMost(1000L)
        if (lastProgress.put(fileName, permille to waiting) == (permille to waiting)) return CoreOutcome.Answered(Unit)
        return sendRequest(
            RoomRequest(
                progress = centraid.core.v1.RoomDownloadProgress(
                    file_name = fileName,
                    done_bytes = done,
                    total_bytes = total,
                    waiting_for_wifi = waiting,
                ),
            ),
        )
    }

    private suspend fun sendRequest(request: RoomRequest): CoreOutcome<Unit> =
        sendLock.withLock {
            applyResponse(callCore(Envelope(request_id = 0, request = Request(room = request))), asker = null)
        }

    suspend fun tap(instance: Long, selectorId: String, field: String = "", seq: Long = 0L): CoreOutcome<Unit> =
        send(instance, RoomEvent(tap = RoomTap(selector_id = selectorId, field_selector_id = field, seq = seq)))

    suspend fun change(instance: Long, change: RoomChange): CoreOutcome<Unit> =
        send(instance, RoomEvent(change = change))

    suspend fun scrolled(instance: Long, anchorSelectorId: String, fractionMilli: Int): CoreOutcome<Unit> =
        send(
            instance,
            RoomEvent(
                scrolled = RoomScrolled(
                    anchor_selector_id = anchorSelectorId,
                    anchor_fraction_milli = fractionMilli,
                ),
            ),
        )

    suspend fun canvas(instance: Long, event: RoomCanvasEvent): CoreOutcome<Unit> =
        send(instance, RoomEvent(canvas = event))

    /**
     * Resolve photo owner refs to existing, explicitly embeddable Store image paths. A [picture] lookup
     * takes the photo's preview while its original is not on this phone (a restore in progress).
     */
    suspend fun resolvePhotoPaths(
        scopeKey: String,
        refs: List<String>,
        accepts: (String) -> Boolean = ::drawsWhole,
        supersedes: Boolean = true,
        picture: Boolean = true,
        library: Boolean = false,
    ): Map<String, String> =
        lookupPhotoPaths(scopeKey, refs, accepts, supersedes, picture, tile = false, library) ?: emptyMap()

    /** Playback and the neighbouring thumbnails are requested together. Neither supersedes the other. */
    suspend fun resolvePhotoVideoPath(scopeKey: String, ref: String): String? =
        resolvePhotoPaths(
            scopeKey,
            listOf(ref),
            accepts = { it.startsWith("video/") },
            supersedes = false,
            picture = false,
            library = true,
        )[ref]

    /** The grid's tiles, a restore's stand-in being the thumbnail; null when the lookup was not answered. */
    suspend fun resolveTilePaths(scopeKey: String, refs: List<String>): Map<String, String>? =
        lookupPhotoPaths(scopeKey, refs, ::drawsPoster, supersedes = true, picture = true, tile = true, library = false)

    private suspend fun lookupPhotoPaths(
        scopeKey: String,
        refs: List<String>,
        accepts: (String) -> Boolean,
        supersedes: Boolean,
        picture: Boolean,
        tile: Boolean,
        library: Boolean,
    ): Map<String, String>? {
        val revision = synchronized(photoResolutionLock) {
            val state = activePhotoResolutionScopes[scopeKey] ?: return null
            if (supersedes) ++state.requestRevision
            state.scopeRevision to state.requestRevision
        }
        val paths = linkedMapOf<String, String>()
        for (batch in refs.asSequence().filter(String::isNotBlank).distinct().chunked(MAX_CONTENT_URLS)) {
            currentCoroutineContext().ensureActive()
            val response = when (
                val outcome = callCore(
                    Envelope(
                        request_id = 0,
                        request = Request(
                            content_urls = ContentUrlRequest(
                                refs = batch.map { ref ->
                                    ContentRef(content_id = ref, owner_type = "photo", owner_id = ref, picture = picture, tile = picture && tile)
                                },
                            ),
                        ),
                    ),
                )
            ) {
                is CoreOutcome.Answered -> outcome.value.response?.content_urls
                is CoreOutcome.Failed -> null
            } ?: return null

            currentCoroutineContext().ensureActive()
            if (!isCurrentPhotoResolution(scopeKey, revision.first, revision.second, supersedes)) return null
            val asked = batch.toHashSet()
            response.urls.forEach { url ->
                if (url.content_id !in asked || !url.embeddable) return@forEach
                if (url.source == ContentSource.CONTENT_SOURCE_OS_LIBRARY) {
                    val uri = when {
                        picture && url.media_type.startsWith("image/") && accepts(url.media_type) &&
                            url.os_ref.startsWith("image:") -> org.centraid.android.session.LibraryRoll.uriOf(url.os_ref)?.toString()
                        url.media_type.startsWith("video/") &&
                            ((picture && accepts("image/jpeg")) || (library && accepts(url.media_type))) ->
                            libraryVideoUri(url.os_ref)
                        else -> null
                    }
                    val kept = url.kept_path.orEmpty()
                    if (kept.isEmpty()) {
                        if (uri != null) paths[url.content_id] = uri
                    } else {
                        paths[url.content_id] = withContext(Dispatchers.IO) { uri?.takeIf(libraryOpens) ?: kept }
                    }
                    return@forEach
                }
                if (url.source != ContentSource.CONTENT_SOURCE_STORE || !accepts(url.media_type)) return@forEach
                val path = url.path.orEmpty()
                if (path.isNotEmpty()) {
                    val validPath = withContext(Dispatchers.IO) {
                        File(path).takeIf { it.isAbsolute && it.isFile }?.absolutePath
                    }
                    if (validPath != null) {
                        paths[url.content_id] = if (picture && url.media_type.startsWith("video/")) {
                            android.net.Uri.fromFile(File(validPath)).toString()
                        } else validPath
                    }
                }
            }
        }
        return paths.takeIf { isCurrentPhotoResolution(scopeKey, revision.first, revision.second, supersedes) }
    }

    /** Where a Live Photo's moving part is, which the core named as one of this phone's own. */
    suspend fun livePhotoPlace(clip: String): centraid.core.v1.ContentUrl? {
        val asked = Envelope(
            request_id = 0,
            request = Request(content_urls = ContentUrlRequest(refs = listOf(ContentRef(content_id = clip)))),
        )
        return (callCore(asked) as? CoreOutcome.Answered)?.value?.response?.content_urls?.urls?.firstOrNull()
    }

    /** The file a document preview draws from: the blob named by its hex hash, fetched into the Store when it is not there. */
    suspend fun documentFile(contentHash: String): String? {
        if (contentHash.length != 64 || !contentHash.all { it in "0123456789abcdefABCDEF" }) return null
        val outcome = callCore(
            Envelope(
                request_id = 0,
                request = Request(
                    fetch_original = centraid.core.v1.FetchOriginalRequest(
                        content_hash = contentHash.lowercase().decodeHex(),
                        paint_marks = true,
                    ),
                ),
            ),
        )
        val response = (outcome as? CoreOutcome.Answered)?.value?.response?.fetch_original ?: return null
        val landed = response.outcome == centraid.core.v1.FetchOutcome.FETCH_OUTCOME_LANDED ||
            response.outcome == centraid.core.v1.FetchOutcome.FETCH_OUTCOME_ALREADY_HELD
        if (!landed || response.path.isEmpty()) return null
        return withContext(Dispatchers.IO) { File(response.path).takeIf { it.isAbsolute && it.isFile }?.absolutePath }
    }

    fun activatePhotoResolutionScope(scopeKey: String) {
        synchronized(photoResolutionLock) {
            val state = activePhotoResolutionScopes[scopeKey]
            if (state == null) activePhotoResolutionScopes[scopeKey] = PhotoResolutionState(++nextPhotoScopeRevision)
            else state.activeOwners++
        }
    }

    fun clearPhotoResolutionScope(scopeKey: String) {
        synchronized(photoResolutionLock) {
            val state = activePhotoResolutionScopes[scopeKey] ?: return
            state.activeOwners--
            if (state.activeOwners <= 0) {
                activePhotoResolutionScopes.remove(scopeKey)
            }
        }
    }

    private fun isCurrentPhotoResolution(scopeKey: String, scopeRevision: Long, requestRevision: Long, supersedes: Boolean = true): Boolean =
        synchronized(photoResolutionLock) {
            val state = activePhotoResolutionScopes[scopeKey]
            state != null && state.scopeRevision == scopeRevision && (!supersedes || state.requestRevision == requestRevision)
        }

    private class PhotoResolutionState(val scopeRevision: Long) {
        var requestRevision: Long = 0L
        var activeOwners: Int = 1
    }

    fun coverSecureRoomsImmediately() {
        synchronized(secureCacheLock) {
            if (backgrounded) return@synchronized
            backgrounded = true
            val secureSnapshots = (byTab.value.values + underByTab.value.values)
                .filter { it.room?.secure == true }
            val cachedEpoch = secureSnapshots
                .maxOfOrNull { it.secure_epoch } ?: 0L
            minimumSecureEpoch = maxOf(minimumSecureEpoch, cachedEpoch) + 1L
            secureSnapshots.forEach { rememberSecureRevision(it.instance, it.revision) }
            byTab.value = byTab.value.mapValues { (_, shown) ->
                if (shown.room?.secure == true) {
                    maskedSecureSnapshot(shown)
                } else shown
            }
            underByTab.value = underByTab.value.mapValues { (_, shown) ->
                if (shown.room?.secure == true) maskedSecureSnapshot(shown) else shown
            }
        }
    }

    suspend fun background() {
        coverSecureRoomsImmediately()
        sendLock.withLock {
            applyResponse(callLifecycle(RoomLifecycle.Phase.PHASE_BACKGROUND), asker = null)
        }
    }

    suspend fun foreground() {
        sendLock.withLock {
            // Core returns an authoritative locked top for secure tabs. Keep the epoch floor
            // raised while applying it so queued pre-background events cannot win this race.
            val outcome = callLifecycle(RoomLifecycle.Phase.PHASE_FOREGROUND)
            if (outcome is CoreOutcome.Answered) synchronized(secureCacheLock) { backgrounded = false }
            applyResponse(outcome, asker = null)
        }
    }

    private suspend fun callLifecycle(phase: RoomLifecycle.Phase): CoreOutcome<Envelope> {
        val lifecycle = RoomLifecycle(
            phase = phase,
            biometry = if (phase == RoomLifecycle.Phase.PHASE_FOREGROUND) biometry else "",
        )
        return callCore(Envelope(request_id = 0, request = Request(room = RoomRequest(lifecycle = lifecycle))))
    }

    private var lockTimer: Job? = null

    private fun askWhenLockIsDue(inMs: Long) {
        lockTimer?.cancel()
        lockTimer = null
        if (inMs <= 0) return
        lockTimer = scope.launch {
            delay(inMs)
            sendLock.withLock {
                lockTimer = null
                applyResponse(callLifecycle(RoomLifecycle.Phase.PHASE_IDLE), asker = null)
            }
        }
    }

    internal var minuteClock: () -> Long = System::currentTimeMillis

    /** Ask now, then at each wall-minute boundary while this room is in front. */
    suspend fun keepTime(instance: Long) {
        while (true) {
            val start = minuteClock()
            sendRequest(RoomRequest(send = RoomSend(instance = instance, event = RoomEvent(minute = RoomMinute()))))
            val now = minuteClock()
            // A slow request or a clock adjustment crossed a minute. Catch up once before sleeping.
            val sameMinute = start.floorDiv(60_000L) == now.floorDiv(60_000L)
            delay(if (sameMinute) 60_000L - now.mod(60_000L) else 1L)
        }
    }

    suspend fun openDeepLink(
        url: String,
        tab: String = activeTab.value,
        ownerVaultId: String = "",
    ): CoreOutcome<Unit> {
        return sendOpen(
            RoomOpen(
                deep_link = url,
                can_pin_widget = canPinWidget(),
                wallpaper_colors = Build.VERSION.SDK_INT >= 31,
                tab = tab,
                root = false,
                platform = PLATFORM,
                time_zone = ZoneId.systemDefault().id,
                photo_delete_supported = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R,
                biometry = biometry,
                first_weekday = firstWeekday(),
                currency = regionCurrency(),
                no_camera = noCamera,
                no_pdf_search = !searchesPdfPages(),
                pickers_leave = true,
                cannot_open = cannotOpen,
                owner_vault_id = ownerVaultId,
            ),
        )
    }

    private suspend fun sendOpen(open: RoomOpen): CoreOutcome<Unit> = sendLock.withLock {
        val outcome = callCore(
            Envelope(request_id = 0, request = Request(room = RoomRequest(open_ = open))),
        )
        applyAct(outcome, asker = null)
    }

    private var shareInboxReady = false
    private var pendingShareInbox: File? = null

    fun requestShareInboxDrain(inbox: File) {
        synchronized(secureCacheLock) {
            if (!shareInboxReady) {
                pendingShareInbox = inbox
                return
            }
        }
        scope.launch {
            ShareInboxWriter.drainPending(inbox) { drainShareIn(it) }
        }
    }

    private suspend fun drainShareIn(inboxDir: File): CoreOutcome<ShareInResponse> =
        when (
            val outcome = callCore(
                Envelope(
                    request_id = 0,
                    request = Request(share_in = ShareInRequest(inbox_dir = inboxDir.absolutePath)),
                ),
            )
        ) {
            is CoreOutcome.Failed -> outcome
            is CoreOutcome.Answered -> {
                val response = outcome.value.response?.share_in ?: ShareInResponse()
                if (response.notice.isNotEmpty()) tell(response.notice)
                CoreOutcome.Answered(response)
            }
        }

    fun tell(sentence: String) {
        noticeState.value = RoomStatusLine(sentence = sentence, seq = noticeSeq.incrementAndGet())
    }

    private fun applyAct(outcome: CoreOutcome<Envelope>, asker: Long?): CoreOutcome<Unit> {
        noticeState.value = null
        if (outcome is CoreOutcome.Failed) tell(KitWords.CORE_REQUEST_FAILED)
        return applyResponse(outcome, asker)
    }

    private fun applyResponse(outcome: CoreOutcome<Envelope>, asker: Long?): CoreOutcome<Unit> = when (outcome) {
        is CoreOutcome.Failed -> {
            Log.w(LOG_TAG, "room: ${outcome.failure}")
            outcome
        }
        is CoreOutcome.Answered -> {
            val room = outcome.value.response?.room
            val priorFloor = minimumSecureEpoch
            val staleRoomResponse = room != null && room.secure_epoch < priorFloor
            val responseActiveTab = room?.shown.orEmpty()
                .lastOrNull { it.transition != RoomTransition.ROOM_TRANSITION_RELOAD }
                ?.tab
                ?.ifEmpty { DEFAULT_TAB }
                ?: selectedTab.value
            val inactiveSecureInstances = room?.shown.orEmpty()
                .filter { shown ->
                    shown.room?.secure == true &&
                        shown.transition == RoomTransition.ROOM_TRANSITION_RELOAD &&
                        shown.tab.ifEmpty { DEFAULT_TAB } != responseActiveTab
                }
                .mapTo(HashSet()) { it.instance }
            room?.takeUnless { staleRoomResponse }?.let {
                val shownEpoch = it.shown.filter { shown -> shown.room?.secure == true }.maxOfOrNull { shown -> shown.secure_epoch } ?: 0L
                minimumSecureEpoch = maxOf(minimumSecureEpoch, it.secure_epoch, shownEpoch)
            }
            room?.shown.orEmpty().forEach { shown ->
                only?.takeIf { it.first != shown.tab }?.second?.invoke(shown) ?: applyShown(shown)
            }
            val effects = room?.effects.orEmpty().filterNot { effect ->
                staleRoomResponse && isSecureEffect(effect)
            }.filterNot { effect ->
                val ownerCancel = effect.owner_check?.cancel == true
                val inactiveRoomEffect = asker ?: room?.shown?.lastOrNull()?.instance
                inactiveRoomEffect in inactiveSecureInstances && !ownerCancel &&
                    (effect.owner_check != null || effect.clipboard_copy?.sealed_ == true || effect.preview_file != null ||
                        effect.show_sealed_file != null)
            }
            if (effects.any { it.owner_check?.cancel == true }) {
                ownerPromptCancellationRevision.incrementAndGet()
            }
            val instance = asker ?: room?.shown?.lastOrNull()?.instance
            if (effects.isNotEmpty() && instance != null) {
                performRoomEffects(
                    instance,
                    effects,
                    room?.secure_epoch ?: minimumSecureEpoch,
                    ownerPromptCancellationRevision.get(),
                )
            }
            askWhenLockIsDue(room?.locks_in_ms ?: 0L)
            CoreOutcome.Answered(Unit)
        }
    }

    private fun performRoomEffects(
        instance: Long,
        effects: List<ShellEffect>,
        responseEpoch: Long,
        ownerRevisionAtResponse: Long,
    ) {
        scope.launch {
            effects.forEach { effect ->
                if (!claimRoomEffect(instance, effect.effect_id)) return@forEach
                // The epoch may advance after the response was accepted but before this coroutine
                // reaches the platform. Never open a stale Locker prompt or restore its clipboard.
                if (isSecureEffect(effect) && responseEpoch < minimumSecureEpoch) return@forEach
                // A front-core cancel can arrive after the response but before this queued prompt
                // starts. Do not briefly reopen a prompt whose old room has already been evicted.
                if (effect.owner_check != null && !effect.owner_check!!.cancel &&
                    ownerRevisionAtResponse != ownerPromptCancellationRevision.get()
                ) return@forEach
                if (effect.store_read != null) {
                    answerStoreRead(effect)
                } else {
                    val picks = effect.pick_photo != null
                    if (picks) pickingState.value = instance
                    try {
                        answerRoomEffect(instance, effect, ownerRevisionAtResponse)
                    } finally {
                        if (picks) pickingState.value = null
                    }
                }
            }
        }
    }

    private class Rendering(val tab: String, val depth: Int, val job: String)

    private val renderings = java.util.concurrent.ConcurrentHashMap<Long, Rendering>()

    private fun rememberRendering(instance: Long, job: String) {
        val page = byTab.value.values.firstOrNull { it.instance == instance } ?: return
        renderings[instance] = Rendering(page.tab.ifEmpty { DEFAULT_TAB }, page.depth, job)
    }

    /** Stops an edited copy being made for a page that has closed. */
    private fun stopLeftRenderings(shown: RoomShown) {
        val tab = shown.tab.ifEmpty { DEFAULT_TAB }
        val left = renderings.filter { (instance, page) ->
            page.tab == tab && instance != shown.instance && when (shown.transition) {
                RoomTransition.ROOM_TRANSITION_POP -> page.depth > shown.depth
                RoomTransition.ROOM_TRANSITION_REPLACE -> true
                else -> false
            }
        }
        left.forEach { (instance, page) ->
            renderings.remove(instance)
            PhotoEditJobs.stop(page.job)
        }
    }

    private suspend fun answerRoomEffect(instance: Long, effect: ShellEffect, ownerRevisionAtResponse: Long) {
        val edit = effect.render_edit?.takeIf { !it.cancel }
        if (edit != null) rememberRendering(instance, edit.job_id)
        val ownerRevision = if (effect.owner_check != null && !effect.owner_check!!.cancel) {
            ownerRevisionAtResponse
        } else {
            null
        }
        if (ownerRevision != null && ownerPromptCancellationRevision.get() != ownerRevision) return
        val telling = edit?.takeIf { it.progress_selector_id.isNotEmpty() }?.let { scope.launch { tellProgress(instance, it) } }
        val result = try {
            roomEffectDispatcher.perform(effect)
        } finally {
            telling?.cancel()
        }
        // A vault switch or relock can cancel a native prompt while this performer is suspended.
        // Its callback belongs to the evicted room and must not be sent into the new foreground.
        if (ownerRevision != null && ownerPromptCancellationRevision.get() != ownerRevision) return
        send(instance, ShellEffectAnswers.roomResult(effect, result))
    }

    private suspend fun tellProgress(instance: Long, edit: ShellRenderEdit) = PhotoEditJobs.progress(edit.job_id).collect {
        canvas(
            instance,
            RoomCanvasEvent(
                selector_id = edit.progress_selector_id,
                photo_rendering = RoomPhotoRendering(job_id = edit.job_id, done_permille = it),
            ),
        )
    }

    private fun isSecureEffect(effect: ShellEffect): Boolean =
        effect.owner_check != null || effect.preview_file != null || effect.show_sealed_file != null ||
            effect.clipboard_copy?.clear_owned == true || effect.clipboard_copy?.sealed_ == true

    /** Room responses can be replayed while the caller is reloading; every effect runs once. */
    private fun claimRoomEffect(instance: Long, effectId: Long): Boolean = synchronized(effectClaimLock) {
        val key = instance to effectId
        if (!claimedRoomEffects.add(key)) return@synchronized false
        while (claimedRoomEffects.size > MAX_CLAIMED_ROOM_EFFECTS) {
            claimedRoomEffects.remove(claimedRoomEffects.first())
        }
        true
    }

    private suspend fun performShellEffect(effect: ShellEffect): ShellEffectResult =
        try {
            shellEffectPerformer?.invoke(effect)
                ?: ShellEffectResult(effect_id = effect.effect_id, failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
        } catch (cancelled: kotlinx.coroutines.CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            ShellEffectResult(effect_id = effect.effect_id, failed = ShellFailed(reason = EffectReason.FAILED))
        }

    private fun performCoreEffect(effect: ShellEffect) {
        val ownerCancel = effect.owner_check?.cancel == true
        val clearOwnedClipboard = effect.clipboard_copy?.clear_owned == true
        if (ownerCancel || clearOwnedClipboard) {
            // These are one-way controls from the front core, not room asks. Their IDs are
            // allocated by the originating Home entry; ignore a replay but never dedupe the
            // ID-zero PhoneWatch/ReleaseGrant updates that share this event stream.
            if (effect.effect_id != 0L && !claimGlobalControl(effect.effect_id)) return
            if (ownerCancel) ownerPromptCancellationRevision.incrementAndGet()
        }
        scope.launch {
            if (effect.store_read == null) {
                try {
                    shellEffectPerformer?.invoke(effect)
                } catch (cancelled: kotlinx.coroutines.CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    // Out-of-band controls have no result channel to send a failure on.
                }
                return@launch
            }
            answerStoreRead(effect)
        }
    }

    private suspend fun answerStoreRead(effect: ShellEffect) {
        val read = requireNotNull(effect.store_read)
        val pending = PendingFolderGrant()
        fun unavailable() = FollowRequest(
            verb = centraid.core.v1.FollowVerb.FOLLOW_VERB_PASS,
            system = read.system,
            ask_id = effect.effect_id,
            grant = centraid.core.v1.FollowGrant.FOLLOW_GRANT_UNAVAILABLE,
        )
        try {
            val answer = try {
                followReadPerformer?.invoke(effect, pending) ?: unavailable()
            } catch (cancelled: kotlinx.coroutines.CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                unavailable()
            }
            suspend fun submit() {
                val outcome = callCore(Envelope(request_id = 0, request = Request(follow = answer)))
                val followed = (outcome as? CoreOutcome.Answered)?.value?.response?.follow
                if (followed != null && !followed.stale && !followed.declined) {
                    if (answer.grant == centraid.core.v1.FollowGrant.FOLLOW_GRANT_GRANTED) pending.accept()
                    followPassAccepted?.invoke(answer)
                }
                logFollow(answer.system, outcome)
            }
            currentCoroutineContext().ensureActive()
            // A cancellation between committing a folder and receiving the answer
            // must not revoke the grant the core just accepted.
            if (pending.active) withContext(NonCancellable) { submit() } else submit()
        } finally {
            if (pending.active) withContext(NonCancellable) { pending.discard() }
        }
    }

    private fun claimGlobalControl(effectId: Long): Boolean = synchronized(effectClaimLock) {
        if (!claimedGlobalControls.add(effectId)) return@synchronized false
        while (claimedGlobalControls.size > MAX_CLAIMED_ROOM_EFFECTS) {
            claimedGlobalControls.remove(claimedGlobalControls.first())
        }
        true
    }

    private fun applyShown(shown: RoomShown) {
        synchronized(secureCacheLock) {
            if (shown.room?.secure == true) {
                if (backgrounded || shown.secure_epoch < minimumSecureEpoch) return
                val revisionFloor = secureRevisionFloors[shown.instance]
                if (revisionFloor != null && shown.revision <= revisionFloor) return
                minimumSecureEpoch = maxOf(minimumSecureEpoch, shown.secure_epoch)
            }
            val tab = shown.tab.ifEmpty { DEFAULT_TAB }
            if (tab == CHAT_TAB && chatRoomsShown.add(shown.instance)) onChatRoomShown?.invoke()
            val current = byTab.value[tab]
            if (current?.instance == shown.instance && shown.revision <= current.revision) return
            val sheet = shown.room?.kind.drawsOver()
            val covered = current?.room?.kind.drawsOver()
            val locks = shown.room?.secure == true && current?.room?.secure == true && shown.revision > current.revision
            if (covered && !sheet && shown.transition == RoomTransition.ROOM_TRANSITION_RELOAD &&
                current?.instance != shown.instance && !locks
            ) {
                val under = underByTab.value[tab]
                if (under?.instance == shown.instance && shown.revision > under.revision) {
                    underByTab.value = underByTab.value + (tab to shown)
                }
                return
            }
            // Built before the room on screen opened: it must not close it.
            if (shown.transition == RoomTransition.ROOM_TRANSITION_RELOAD && current != null &&
                current.instance != shown.instance && shown.revision < current.revision
            ) return
            if (shown.room?.kind == RoomKind.ROOM_KIND_CHAT) chatBelow[tab] = shown
            val beneath = when {
                shown.room?.kind == RoomKind.ROOM_KIND_DRAWER && current?.room?.kind != RoomKind.ROOM_KIND_CHAT -> chatBelow[tab]
                else -> current
            }
            underByTab.value = when {
                !sheet -> underByTab.value - tab
                beneath != null && !covered -> underByTab.value + (tab to beneath)
                else -> underByTab.value
            }
            val inactiveSecureReload = shown.room?.secure == true &&
                shown.transition == RoomTransition.ROOM_TRANSITION_RELOAD && selectedTab.value != tab
            if (inactiveSecureReload) ownerPromptCancellationRevision.incrementAndGet()
            if (shown.transition != RoomTransition.ROOM_TRANSITION_RELOAD && selectedTab.value != tab) {
                maskCachedSecureTab(selectedTab.value)
            }
            byTab.value = byTab.value + (tab to if (inactiveSecureReload) maskedSecureSnapshot(shown) else shown)
            if (shown.room?.key == "welcome") {
                shareInboxReady = false
            } else if (shown.room?.kind == RoomKind.ROOM_KIND_HOME) {
                shareInboxReady = shown.room?.ready != null
                if (shareInboxReady) pendingShareInbox?.let { inbox ->
                    pendingShareInbox = null
                    requestShareInboxDrain(inbox)
                }
            }
            if (shown.room?.secure == true) rememberSecureRevision(shown.instance, shown.revision)
            stopLeftRenderings(shown)
            if (shown.transition != RoomTransition.ROOM_TRANSITION_RELOAD) {
                selectedTab.value = tab
            }
        }
    }

    /** Drop cached headers, blocks, forms, and effects before a secure tab becomes covered. */
    private fun maskCachedSecureTab(tab: String) {
        val cached = byTab.value[tab] ?: return
        if (cached.room?.secure != true) return
        ownerPromptCancellationRevision.incrementAndGet()
        byTab.value = byTab.value + (tab to maskedSecureSnapshot(cached))
    }

    private fun maskedSecureSnapshot(shown: RoomShown): RoomShown {
        val room = shown.room ?: return shown
        return RoomShown(
            tab = shown.tab,
            instance = shown.instance,
            depth = shown.depth,
            transition = shown.transition,
            room = Room(
                kind = room.kind,
                key = room.key,
                loading = RoomLoading(),
                secure = true,
                hue_key = room.hue_key,
            ),
            secure_epoch = shown.secure_epoch,
            revision = shown.revision,
        )
    }

    private fun rememberSecureRevision(instance: Long, revision: Long) {
        secureRevisionFloors.remove(instance)
        secureRevisionFloors[instance] = revision
        while (secureRevisionFloors.size > MAX_SECURE_REVISION_FLOORS) {
            val visibleSecureInstances = byTab.value.values
                .filter { it.room?.secure == true }
                .mapTo(HashSet()) { it.instance }
            val expired = secureRevisionFloors.keys.firstOrNull { it !in visibleSecureInstances } ?: break
            secureRevisionFloors.remove(expired)
        }
    }

    private fun logFollow(system: String, outcome: CoreOutcome<Envelope>) {
        when (outcome) {
            is CoreOutcome.Failed -> Log.w(LOG_TAG, "follow $system: ${outcome.failure}")
            is CoreOutcome.Answered -> outcome.value.response?.follow?.sentence?.takeIf(String::isNotBlank)
                ?.let { Log.i(LOG_TAG, "follow $system: $it") }
        }
    }

    companion object {
        const val PLATFORM: String = "android"

        @Volatile
        var biometry: String = ""

        @Volatile
        var noCamera: Boolean = false

        @Volatile
        var cannotOpen: List<String> = emptyList()

        const val DEFAULT_TAB: String = "home"
        const val CHAT_TAB: String = "chat"
        const val APPEARANCE_KEY: String = "settings.appearance"
        const val APPEARANCE_SYSTEM: String = "system"
        const val APPEARANCE_LIGHT: String = "light"
        const val APPEARANCE_DARK: String = "dark"
        const val MAX_CONTENT_URLS = 100
        private const val LOG_TAG = "Centraid"
        private const val MAX_CLAIMED_ROOM_EFFECTS = 2_048
        private const val MAX_SECURE_REVISION_FLOORS = 2_048
    }
}

/** A sheet or the list of chats is drawn over the room beneath it, which stays shown. */
internal fun RoomKind?.drawsOver(): Boolean = this == RoomKind.ROOM_KIND_SHEET || this == RoomKind.ROOM_KIND_DRAWER

internal fun appearanceValue(found: Boolean, json: String): String {
    if (!found || json.isEmpty()) return RoomClient.APPEARANCE_SYSTEM
    val parsed = runCatching { Regex("\\\"value\\\"\\s*:\\s*\\\"([^\\\"]*)\\\"").find(json)?.groupValues?.get(1) }
        .getOrDefault(RoomClient.APPEARANCE_SYSTEM)
    return parsed?.takeIf {
        it == RoomClient.APPEARANCE_SYSTEM || it == RoomClient.APPEARANCE_LIGHT || it == RoomClient.APPEARANCE_DARK
    } ?: RoomClient.APPEARANCE_SYSTEM
}

/** The region's first day of the week as the ISO weekday the core counts in (1 Monday … 7 Sunday). */
internal fun firstWeekday(): Int = (java.util.Calendar.getInstance().firstDayOfWeek + 5) % 7 + 1

/** The ISO 4217 code of the region's currency; empty where the region has none. */
internal fun regionCurrency(): String =
    runCatching { java.util.Currency.getInstance(java.util.Locale.getDefault())?.currencyCode }.getOrNull().orEmpty()

/** What a room draws from its bytes: a photograph, and a document's PDF page. */
internal fun drawsWhole(mediaType: String): Boolean =
    mediaType.startsWith("image/") || mediaType.startsWith("application/pdf")

internal fun drawsPoster(mediaType: String): Boolean = drawsWhole(mediaType) || mediaType.startsWith("video/")

internal fun libraryVideoUri(osRef: String): String? =
    org.centraid.android.session.LibraryRoll.uriOf(osRef)?.takeIf { org.centraid.android.backup.LibraryRefs.row(osRef)?.video == true }?.toString()

internal val centraid.core.v1.Room.isWall: Boolean get() = ready?.blocks?.firstOrNull()?.wall != null
