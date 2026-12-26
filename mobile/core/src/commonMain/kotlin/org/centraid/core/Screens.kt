package org.centraid.core

import centraid.core.v1.AppLifecycle
import centraid.core.v1.EffectRequest
import centraid.core.v1.EffectResult
import centraid.core.v1.Envelope
import centraid.core.v1.Environment
import centraid.core.v1.MemoryWarning
import centraid.core.v1.InstanceEvent
import centraid.core.v1.NavEvent
import centraid.core.v1.Navigation
import centraid.core.v1.Request
import centraid.core.v1.ScreenEvent
import centraid.core.v1.ScreenRequest
import centraid.core.v1.ScreenUpdate
import centraid.core.v1.ShellFact
import centraid.core.v1.SnapshotRequest
import centraid.core.v1.ViewState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

public class Screens(
    /** The core the runtime stands on: the shell's effect performers reach its doors through it. */
    public val core: CentraidCore,
    private val scope: CoroutineScope,
) {
    // Acquire before core.call hops dispatcher: concurrent IO scheduling must not
    // apply an older keystroke after a newer one. Other core doors and the event
    // reader keep their existing concurrency and handle-lifetime protection.
    private val requests = Mutex()
    private val updates = Mutex()
    private val navigationState = MutableStateFlow<Navigation?>(null)
    private val viewStates = MutableStateFlow<Map<Long, ViewState>>(emptyMap())
    private val pendingEffects = Channel<EffectRequest>(Channel.UNLIMITED)

    /** Instances Rust closed: a late push for one must not bring it back. */
    private val closedInstances = mutableSetOf<Long>()

    /** Instances the shell reported popped. */
    private val shellPopped = MutableStateFlow<Set<Long>>(emptySet())

    /** The route stack per tab and the selected tab, or `null` before [start]. */
    public val navigation: StateFlow<Navigation?> = navigationState.asStateFlow()

    /** The latest view state of every open screen instance, by instance id. */
    public val views: StateFlow<Map<Long, ViewState>> = viewStates.asStateFlow()

    /** Platform work Rust asks for; each is answered once with [answer]. */
    public val effects: Flow<EffectRequest> = pendingEffects.receiveAsFlow()

    /** Start applying the updates the core pushes. Call once, before [start]. */
    public fun attach(): Job = scope.launch(start = CoroutineStart.UNDISPATCHED) {
        core.events.collect { event -> event.screen?.let { apply(it) } }
    }

    /** Open the tabs' roots (the first call) and fetch everything. */
    public suspend fun start(): CoreOutcome<Unit> =
        request(ScreenRequest(snapshot = SnapshotRequest()))

    /** Send an event to one screen instance. */
    public suspend fun send(instance: Long, event: ScreenEvent): CoreOutcome<Unit> =
        request(ScreenRequest(send = InstanceEvent(instance = instance, event = event)))

    /** Report a tap on a link or a back-swipe; Rust moves the stack. */
    public suspend fun navigate(event: NavEvent): CoreOutcome<Unit> {
        event.popped?.let { popped -> shellPopped.update { it + popped.instance } }
        return request(ScreenRequest(nav = event))
    }

    /** Whether the shell itself popped [instance] (a back or a Cancel), as opposed to the core closing it. */
    public fun wasPopped(instance: Long): Boolean = instance in shellPopped.value

    /**
     * Report the device's locale and zone (Rust formats from them), the platform, and whether it
     * deletes from its photo library behind its own confirmation (Free up space is offered only then),
     * and whether it keeps 12-hour time (`hourCycle12`; Rust words every time by it).
     */
    public suspend fun environment(
        locale: String,
        zone: String,
        platform: String = "android",
        libraryDeletes: Boolean = false,
        hourCycle12: Boolean = false,
    ): CoreOutcome<Unit> =
        request(
            ScreenRequest(
                environment = Environment(locale = locale, zone = zone, platform = platform, library_deletes = libraryDeletes, hour_cycle_12 = hourCycle12),
            ),
        )

    /** Report the app's foreground or background; Rust's screens and the Locker's relock hear it. */
    public suspend fun lifecycle(foreground: Boolean, ownerCheckEffectId: Long = 0L): CoreOutcome<Unit> =
        request(ScreenRequest(lifecycle = AppLifecycle(foreground = foreground, owner_check_effect_id = ownerCheckEffectId)))

    /**
     * Report a fact about the phone: the link, a background window the OS granted, the vaults
     * held, an upload the OS finished. The pass scheduler in Rust decides what it means.
     */
    public suspend fun shellFact(fact: ShellFact): CoreOutcome<Unit> =
        request(ScreenRequest(shell_fact = fact))

    /**
     * The operating system is asking for memory back (iOS `didReceiveMemoryWarning`,
     * Android `onTrimMemory`): the shelf closes every vault's core but the one in front.
     */
    public suspend fun memoryWarning(): CoreOutcome<Unit> =
        request(ScreenRequest(memory_warning = MemoryWarning()))

    /** Answer an effect the shell performed. */
    public suspend fun answer(effect: EffectRequest, result: EffectResult): CoreOutcome<Unit> =
        send(
            effect.instance,
            ScreenEvent(effect_result = result.copy(effect_id = effect.effect_id)),
        )

    private suspend fun request(screen: ScreenRequest): CoreOutcome<Unit> =
        requests.withLock {
            when (val outcome = core.call(Envelope(request_id = 0, request = Request(screen = screen)))) {
                is CoreOutcome.Failed -> outcome
                is CoreOutcome.Answered -> {
                    outcome.value.response?.screen?.update?.let { apply(it) }
                    CoreOutcome.Answered(Unit)
                }
            }
        }

    // Responses and the event reader can arrive on different dispatchers. Keep each
    // revision check and the corresponding write in the same critical section.
    private suspend fun apply(update: ScreenUpdate) = updates.withLock {
        update.navigation?.let { incoming ->
            navigationState.value = navigationState.value
                ?.takeIf { it.revision > incoming.revision }
                ?: incoming
        }
        if (update.views.isNotEmpty() || update.closed.isNotEmpty()) {
            viewStates.value = viewStates.value.toMutableMap().apply {
                update.closed.forEach {
                    closedInstances.add(it)
                    remove(it)
                }
                update.views.forEach { view ->
                    if (view.instance !in closedInstances &&
                        (this[view.instance]?.revision ?: -1L) < view.revision
                    ) {
                        this[view.instance] = view
                    }
                }
            }
        }
        update.effects.forEach { pendingEffects.trySend(it) }
    }
}
