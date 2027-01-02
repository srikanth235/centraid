package org.centraid.android.notify

import android.content.Intent
import android.net.Uri
import centraid.core.v1.Envelope
import centraid.core.v1.PendingNotification
import centraid.core.v1.Response
import centraid.core.v1.Room
import centraid.core.v1.RoomLoading
import centraid.core.v1.RoomOpen
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomResponse
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomTransition
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.centraid.android.room.RoomClient
import org.centraid.core.CoreOutcome
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
@OptIn(ExperimentalCoroutinesApi::class)
class NotifyTapOwnerTest {
    @Test
    fun notificationOpenRequiresPresentMatchingOwnerButOrdinaryDeepLinksRemainUnbound() {
        assertTrue(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "", ""), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "", "alert|x"), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "vault-a", "alert|x"), "vault-b"))
        assertTrue(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "vault-a", "alert|x"), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x?owner_vault_id=vault-b", "vault-a", "alert|x", ownerVerified = false), "vault-a"))
    }

    @Test
    fun oldOwnerQuickAddTapIsNotReplayedIntoTheNewFrontVault() {
        val intent = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("centraid://open/task/new?owner_vault_id=vault-a"),
        )
        NotifyTaps.note(intent)
        val tap = NotifyTaps.takeDeepLink() ?: error("owner-bound shortcut tap is queued")

        assertFalse(NotifyTaps.mayOpen(tap, "vault-b"))
        assertTrue(NotifyTaps.mayOpen(tap, "vault-a"))
    }

    @Test
    fun noVaultIsNotTheSameAsNoAnswer() = runTest {
        val answers = ArrayDeque(listOf(null, "vault-a", "", null))
        val owner = NotifyOwner { answers.removeFirst() }
        val seen = List(4) { owner.refresh() to owner.none }
        assertEquals(listOf("" to false, "vault-a" to false, "" to true, "" to false), seen)
    }

    private fun note(kind: String, owner: String): String {
        val url = "centraid://open/$kind/item-1?owner_vault_id=$owner"
        val intent = Notify.contentIntentFor(
            RuntimeEnvironment.getApplication(),
            PendingNotification(notification_id = "alert|$kind", owner_vault_id = owner, open_url = url),
        )
        NotifyTaps.note(intent)
        NotifyTaps.note(intent)
        return url
    }

    private fun CoroutineScope.home(opens: MutableList<RoomOpen>): RoomClient = RoomClient({ request ->
        val open = requireNotNull(request.request?.room?.open_)
        val shown = when {
            open.deep_link.isNotEmpty() -> {
                opens += open
                RoomShown(
                    tab = open.tab, instance = 2, revision = 3, room = Room(key = "detail", ready = RoomReady()),
                    transition = RoomTransition.ROOM_TRANSITION_PUSH,
                )
            }
            open.key == "loading" -> RoomShown(
                tab = "home", instance = 1, revision = 1, room = Room(key = "home", loading = RoomLoading()),
            )
            else -> RoomShown(
                tab = "home", instance = 1, revision = 2, room = Room(key = "home", ready = RoomReady()),
                transition = RoomTransition.ROOM_TRANSITION_RELOAD,
            )
        }
        CoreOutcome.Answered(Envelope(response = Response(room = RoomResponse(shown = listOf(shown)))))
    }, this)

    @Test
    fun coldTapRetriesAnAbsentLaunchScheduleAfterHomeFinishesAndOpensExactlyOnce() = runTest {
        val opens = mutableListOf<RoomOpen>()
        val rooms = home(opens)
        var launches = 0
        val owner = NotifyOwner { if (++launches == 1) null else "vault-a" }
        val url = note("person", "vault-a")
        owner.refresh()
        repeat(2) { launch { NotifyTaps.flushLinks(rooms, owner) {} } }
        runCurrent()
        rooms.open("loading", root = true)
        runCurrent()
        assertEquals(1, launches)
        assertTrue(opens.isEmpty())
        rooms.open("home")
        runCurrent()
        assertEquals(2, launches)
        assertEquals(url, opens.single().deep_link)
        assertEquals("vault-a", opens.single().owner_vault_id)
        assertFalse(opens.single().root)
        rooms.open("home")
        assertEquals("detail", rooms.tabs.value["home"]?.room?.key)
        assertNull(NotifyTaps.takeDeepLink())
    }

    @Test
    fun aBillTapWaitsForSerializedRefreshesAndSurvivesAnUnknownOwner() = runTest {
        val opens = mutableListOf<RoomOpen>()
        val rooms = home(opens)
        val first = CompletableDeferred<String?>()
        var launches = 0
        val owner = NotifyOwner { if (++launches == 1) first.await() else "vault-a" }
        val url = note("task", "vault-a")
        rooms.open("home", root = true)
        launch { NotifyTaps.flushLinks(rooms, owner) {} }
        launch { owner.refresh() }
        runCurrent()
        assertEquals(1, launches)
        assertTrue(opens.isEmpty())
        first.complete(null)
        runCurrent()
        assertEquals(2, launches)
        assertEquals(url, opens.single().deep_link)
        assertEquals("vault-a", opens.single().owner_vault_id)
    }

    @Test
    fun aColdTapFromAnotherVaultCannotChangeTheActiveScreen() = runTest {
        val opens = mutableListOf<RoomOpen>()
        val rooms = home(opens)
        rooms.open("home", root = true)
        note("person", "vault-a")
        NotifyTaps.flushLinks(rooms, NotifyOwner { "vault-b" }) { error("must not switch tabs") }
        assertTrue(opens.isEmpty())
        assertNull(NotifyTaps.takeDeepLink())
    }
}
