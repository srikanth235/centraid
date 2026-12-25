package org.centraid.android.room

import centraid.core.v1.Envelope
import centraid.core.v1.Request
import centraid.core.v1.Response
import centraid.core.v1.Room
import centraid.core.v1.RoomOpen
import centraid.core.v1.RoomRequest
import centraid.core.v1.RoomResponse
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomTransition
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellOwnerCheck
import org.centraid.core.CoreOutcome
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

class RoomClientRevisionTest {
    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun staleSnapshotCannotReplaceRoomButItsIndependentCleanupEffectStillRuns() = runTest {
        val opened = mutableListOf<String>()
        val performed = mutableListOf<ShellEffect>()
        val client = RoomClient({ request ->
            val key = request.request?.room?.open_?.key
            if (key != null) opened += key
            val shown = when (key) {
                "current" -> RoomShown(tab = "home", instance = 7, revision = 4, room = Room(key = "current"))
                "older" -> RoomShown(tab = "home", instance = 7, revision = 3, room = Room(key = "older"))
                else -> null
            }
            val effects = if (key == "older") {
                listOf(ShellEffect(effect_id = 77, owner_check = ShellOwnerCheck(reason = "", cancel = true)))
            } else emptyList()
            CoreOutcome.Answered(Envelope(response = Response(room = RoomResponse(shown = listOfNotNull(shown), effects = effects))))
        }, this)
        client.shellEffectPerformer = { effect ->
            performed += effect
            ShellEffectResult(effect_id = effect.effect_id, done = ShellDone())
        }

        client.open("current")
        client.open("older")
        advanceUntilIdle()

        assertEquals("current", client.tabs.value["home"]?.room?.key)
        assertEquals(listOf(77L), performed.map { it.effect_id })
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun aLateReloadOfTheRoomBeneathKeepsTheRoomOnScreen() = runTest {
        val client = RoomClient({ request ->
            val shown = when (request.request?.room?.open_?.key) {
                "calendar" -> RoomShown(
                    tab = "home", instance = 2, revision = 3, room = Room(key = "calendar"),
                    transition = RoomTransition.ROOM_TRANSITION_PUSH,
                )
                else -> RoomShown(
                    tab = "home", instance = 1, revision = 2, room = Room(key = "home"),
                    transition = RoomTransition.ROOM_TRANSITION_RELOAD,
                )
            }
            CoreOutcome.Answered(Envelope(response = Response(room = RoomResponse(shown = listOf(shown)))))
        }, this)

        client.open("calendar")
        client.open("home")
        advanceUntilIdle()

        assertEquals("calendar", client.tabs.value["home"]?.room?.key)
    }
}
