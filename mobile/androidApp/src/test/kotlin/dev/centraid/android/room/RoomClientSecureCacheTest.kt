package dev.centraid.android.room

import centraid.core.v1.Envelope
import centraid.core.v1.Event
import centraid.core.v1.Response
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomLifecycle
import centraid.core.v1.RoomResponse
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomSecret
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomTransition
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellClipboardCopy
import centraid.core.v1.ShellOpenSettings
import centraid.core.v1.ShellOwnerCheck
import dev.centraid.core.CoreOutcome
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomClientSecureCacheTest {
    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun foregroundLossCanCoverSecureContentBeforeTheLifecycleRequestRuns() = runTest {
        val events = MutableSharedFlow<Event>(extraBufferCapacity = 1)
        val client = RoomClient(events, { envelope ->
            val key = envelope.request?.room?.open_?.key
            val phase = envelope.request?.room?.lifecycle?.phase
            val shown = when {
                key == "secret" -> listOf(
                    secureShown(
                        instance = 7,
                        revision = 4,
                        secret = "visible-before-stop",
                        transition = RoomTransition.ROOM_TRANSITION_REPLACE,
                    ),
                )
                phase == centraid.core.v1.RoomLifecycle.Phase.PHASE_FOREGROUND ->
                    listOf(secureShown(instance = 7, revision = 5, secret = "", masked = true, secureEpoch = 2))
                else -> emptyList()
            }
            CoreOutcome.Answered(
                Envelope(response = Response(room = RoomResponse(
                    secure_epoch = if (phase == centraid.core.v1.RoomLifecycle.Phase.PHASE_FOREGROUND) 2 else 1,
                    shown = shown,
                ))),
            )
        }, this)

        client.open("secret", tab = "locker")
        assertEquals("visible-before-stop", secretValue(client.tabs.value["locker"]?.room))

        client.coverSecureRoomsImmediately()
        client.coverSecureRoomsImmediately()
        val covered = client.tabs.value.getValue("locker")
        assertNotNull(covered.room?.loading)
        assertNull(covered.room?.ready)
        assertNull(secretValue(covered.room))

        events.emit(Event(room = secureShown(instance = 7, revision = 4, secret = "late-reveal")))
        advanceUntilIdle()
        assertNull(secretValue(client.tabs.value["locker"]?.room))

        client.foreground()
        val reopened = client.tabs.value.getValue("locker")
        assertNotNull(reopened.room?.ready)
        assertEquals("", secretValue(reopened.room))
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun aLockerLeftOpenLocksWhenItsTimeIsUpAndTheSheetOverItCloses() = runTest {
        val asks = mutableListOf<RoomLifecycle.Phase>()
        val client = RoomClient({ envelope ->
            val room = envelope.request?.room
            val phase = room?.lifecycle?.phase?.also { asks += it }
            val shown = when {
                room?.open_?.key == "item" -> secureShown(1, 1, "revealed", transition = RoomTransition.ROOM_TRANSITION_REPLACE)
                room?.open_?.key == "form" -> secureShown(2, 2, "typed", transition = RoomTransition.ROOM_TRANSITION_PUSH)
                    .let { it.copy(room = it.room!!.copy(kind = RoomKind.ROOM_KIND_SHEET)) }
                phase == RoomLifecycle.Phase.PHASE_IDLE -> secureShown(3, 3, "", masked = true)
                else -> null
            }
            val left = if (phase == RoomLifecycle.Phase.PHASE_IDLE) 0L else 90_000L
            CoreOutcome.Answered(
                Envelope(response = Response(room = RoomResponse(secure_epoch = 1, shown = listOfNotNull(shown), locks_in_ms = left))),
            )
        }, this)

        client.open("item", tab = "locker")
        client.open("form", tab = "locker")
        runCurrent()
        assertEquals("typed", secretValue(client.tabs.value["locker"]?.room))
        assertEquals("a sheet leaves the page under it as it was", "revealed", secretValue(client.underSheets.value["locker"]?.room))
        assertTrue(asks.isEmpty())

        advanceUntilIdle()
        assertEquals(listOf(RoomLifecycle.Phase.PHASE_IDLE), asks)
        assertEquals("the wall takes the place of the page and its sheet", 3L, client.tabs.value["locker"]?.instance)
        assertTrue(client.underSheets.value.isEmpty())
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun rustTabActivationInvalidatesSuspendedOwnerCheckResultAndSettlesCancel() = runTest {
        val started = CompletableDeferred<Unit>()
        val finishPrompt = CompletableDeferred<ShellEffectResult>()
        val returnedResults = mutableListOf<Long>()
        val cancelledPrompts = mutableListOf<Long>()
        val client = RoomClient({ envelope ->
            val room = envelope.request?.room
            room?.send?.event?.effect_result?.let { returnedResults += it.effect_id }
            val shown = when (room?.open_?.key) {
                "secret-chat" -> listOf(
                    secureShown(
                        instance = 7,
                        revision = 4,
                        secret = "revealed",
                        transition = RoomTransition.ROOM_TRANSITION_REPLACE,
                    ),
                )
                "home" -> listOf(
                    RoomShown(
                        tab = "home",
                        instance = 2,
                        transition = RoomTransition.ROOM_TRANSITION_REPLACE,
                        room = Room(key = "home"),
                    ),
                )
                else -> emptyList()
            }
            val effects = when (room?.open_?.key) {
                "secret-chat" -> listOf(ShellEffect(effect_id = 51, owner_check = ShellOwnerCheck(reason = "Unlock")))
                "home" -> listOf(ShellEffect(effect_id = 52, owner_check = ShellOwnerCheck(reason = "Unlock", cancel = true)))
                else -> emptyList()
            }
            CoreOutcome.Answered(
                Envelope(response = Response(room = RoomResponse(secure_epoch = 1, shown = shown, effects = effects))),
            )
        }, this)
        client.shellEffectPerformer = { effect ->
            if (effect.owner_check?.cancel == true) {
                cancelledPrompts += effect.effect_id
                ShellEffectResult(effect_id = effect.effect_id, done = ShellDone())
            } else {
                started.complete(Unit)
                finishPrompt.await()
            }
        }

        client.open("secret-chat", tab = "locker")
        runCurrent()
        assertTrue(started.isCompleted)

        client.open("home", tab = "home")
        assertNotNull(client.tabs.value["locker"]?.room?.loading)
        runCurrent() // The Core-supplied cancel settles the old prompt on its owner instance.
        finishPrompt.complete(ShellEffectResult(effect_id = 51, done = ShellDone()))
        advanceUntilIdle()

        assertEquals(listOf(52L), cancelledPrompts)
        assertEquals("only Core's explicit cancel may settle the pending prompt", listOf(52L), returnedResults)
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun coveredSecureChatIsMaskedAndOldSameEpochSnapshotCannotReturnAfterTabSwitch() = runTest {
        val events = MutableSharedFlow<Event>(extraBufferCapacity = 8)
        val performed = mutableListOf<ShellEffect>()
        val client = RoomClient(events, { envelope ->
            val request = envelope.request?.room
            val shown = when {
                request?.open_?.key == "secret-chat" -> listOf(
                    secureShown(
                        instance = 7,
                        revision = 4,
                        secret = "revealed-before-cover",
                        transition = RoomTransition.ROOM_TRANSITION_REPLACE,
                    ),
                )
                request?.open_?.key == "overlay" -> listOf(
                    RoomShown(
                        tab = "locker",
                        instance = 8,
                        depth = 2,
                        transition = RoomTransition.ROOM_TRANSITION_PUSH,
                        room = Room(kind = RoomKind.ROOM_KIND_SYSTEM_PLACE, key = "overlay"),
                    ),
                )
                request?.send?.event?.tap?.selector_id == "back" -> listOf(
                    secureShown(instance = 7, revision = 5, secret = "", masked = true),
                )
                request?.open_?.key == "home" -> listOf(
                    RoomShown(
                        tab = "home",
                        instance = 2,
                        transition = RoomTransition.ROOM_TRANSITION_REPLACE,
                        room = Room(key = "home"),
                    ),
                )
                request?.open_?.key == "locker-refresh" -> listOf(
                    secureShown(
                        instance = 7,
                        revision = 6,
                        secret = "",
                        masked = true,
                        transition = RoomTransition.ROOM_TRANSITION_REPLACE,
                    ),
                )
                request?.open_?.key == "reveal" -> listOf(
                    secureShown(instance = 7, revision = 7, secret = "fresh-owner-checked-reveal"),
                )
                else -> emptyList()
            }
            val effects = if (request?.open_?.key == "reveal") {
                listOf(ShellEffect(effect_id = 41, owner_check = ShellOwnerCheck(reason = "Unlock")))
            } else emptyList()
            CoreOutcome.Answered(
                Envelope(response = Response(room = RoomResponse(secure_epoch = 1, shown = shown, effects = effects))),
            )
        }, this)
        client.shellEffectPerformer = { effect ->
            performed += effect
            ShellEffectResult(effect_id = effect.effect_id, done = ShellDone())
        }
        val attachment = client.attach()
        runCurrent()

        client.open("secret-chat", tab = "locker")
        assertEquals("revealed-before-cover", secretValue(client.tabs.value["locker"]?.room))

        client.open("overlay", tab = "locker")
        assertEquals(8L, client.tabs.value["locker"]?.instance)

        // An already queued reveal from the covered chat has the same instance/epoch/revision.
        events.emit(Event(room = secureShown(instance = 7, revision = 4, secret = "revealed-before-cover")))
        advanceUntilIdle()
        assertEquals(8L, client.tabs.value["locker"]?.instance)

        // Pop returns a fresh masked snapshot at a greater revision.
        client.tap(8, "back")
        assertEquals(7L, client.tabs.value["locker"]?.instance)
        assertEquals(5L, client.tabs.value["locker"]?.revision)
        assertTrue(client.tabs.value["locker"]?.room?.ready != null)
        assertTrue(client.tabs.value["locker"]?.room?.ready?.blocks?.single()?.form?.fields?.single()?.secret?.masked == true)
        assertEquals("", secretValue(client.tabs.value["locker"]?.room))

        // Leaving the secure tab replaces its cached DTO with a value-free loading room.
        client.open("home", tab = "home")
        val covered = client.tabs.value.getValue("locker")
        assertTrue(covered.room?.secure == true)
        assertNotNull(covered.room?.loading)
        assertNull(covered.room?.ready)
        assertNull(secretValue(covered.room))

        // The old equal-revision snapshot stays fenced while the tab is covered.
        events.emit(Event(room = secureShown(instance = 7, revision = 5, secret = "stale-after-cover")))
        advanceUntilIdle()
        assertNotNull(client.tabs.value["locker"]?.room?.loading)
        assertNull(secretValue(client.tabs.value["locker"]?.room))

        // Return is a Core open and supplies a fresh masked snapshot at a greater revision.
        client.open("locker-refresh", tab = "locker")
        assertEquals("locker", client.activeTab.value)
        assertEquals(6L, client.tabs.value["locker"]?.revision)
        assertTrue(client.tabs.value["locker"]?.room?.ready?.blocks?.single()?.form?.fields?.single()?.secret?.masked == true)
        assertEquals("", secretValue(client.tabs.value["locker"]?.room))

        // A new same-epoch, higher-revision snapshot is accepted and its owner prompt still runs.
        client.open("reveal", tab = "locker")
        advanceUntilIdle()
        assertEquals(7L, client.tabs.value["locker"]?.revision)
        assertEquals("fresh-owner-checked-reveal", secretValue(client.tabs.value["locker"]?.room))
        assertEquals(listOf(41L), performed.map { it.effect_id })

        attachment.cancel()
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun inactiveHigherRevisionSecureReloadIsMaskedAndSensitiveEffectsAreSuppressed() = runTest {
        val events = MutableSharedFlow<Event>(extraBufferCapacity = 1)
        val performed = mutableListOf<ShellEffect>()
        val client = RoomClient(events, { envelope ->
            val open = envelope.request?.room?.open_
            val shown = when (open?.key) {
                "home" -> listOf(
                    RoomShown(tab = "home", instance = 2, transition = RoomTransition.ROOM_TRANSITION_REPLACE, room = Room(key = "home")),
                )
                "inactive-reveal" -> listOf(
                    secureShown(
                        instance = 7,
                        revision = 9,
                        secret = "must-not-be-cached",
                        transition = RoomTransition.ROOM_TRANSITION_RELOAD,
                    ),
                )
                else -> emptyList()
            }
            val effects = if (open?.key == "inactive-reveal") {
                listOf(
                    ShellEffect(effect_id = 71, owner_check = ShellOwnerCheck(reason = "Unlock")),
                    ShellEffect(effect_id = 72, clipboard_copy = ShellClipboardCopy(text = "sealed", sealed_ = true)),
                    ShellEffect(effect_id = 73, open_settings = ShellOpenSettings(system = "notifications")),
                )
            } else emptyList()
            CoreOutcome.Answered(
                Envelope(response = Response(room = RoomResponse(secure_epoch = 1, shown = shown, effects = effects))),
            )
        }, this)
        client.shellEffectPerformer = { effect ->
            performed += effect
            ShellEffectResult(effect_id = effect.effect_id, done = ShellDone())
        }
        val attachment = client.attach()

        client.open("home", tab = "home")
        client.open("inactive-reveal", tab = "locker")
        advanceUntilIdle()

        val cached = client.tabs.value.getValue("locker")
        assertEquals("home", client.activeTab.value)
        assertEquals(9L, cached.revision)
        assertNotNull(cached.room?.loading)
        assertNull(cached.room?.ready)
        assertNull(secretValue(cached.room))
        assertEquals(listOf(73L), performed.map { it.effect_id })

        // The value-free cache still advances the revision fence. A delayed same-revision reveal
        // cannot repopulate it; a later active Core response may use a greater revision.
        events.emit(Event(room = secureShown(instance = 7, revision = 9, secret = "late-equal")))
        advanceUntilIdle()
        assertNull(secretValue(client.tabs.value["locker"]?.room))
        attachment.cancel()
    }

    private fun secureShown(
        instance: Long,
        revision: Long,
        secret: String,
        masked: Boolean = false,
        transition: RoomTransition = RoomTransition.ROOM_TRANSITION_RELOAD,
        secureEpoch: Long = 1,
    ) = RoomShown(
        tab = "locker",
        instance = instance,
        depth = 1,
        transition = transition,
        room = Room(
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            key = "chat/thread-secret",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(
                        form = RoomForm(
                            fields = listOf(
                                RoomField(
                                    selector_id = "locker/secret/password",
                                    label = "Password",
                                    secret = RoomSecret(masked = masked, value_ = secret),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
            secure = true,
        ),
        secure_epoch = secureEpoch,
        revision = revision,
    )

    private fun secretValue(room: Room?): String? =
        room?.ready?.blocks?.singleOrNull()?.form?.fields?.singleOrNull()?.secret?.value_
}
