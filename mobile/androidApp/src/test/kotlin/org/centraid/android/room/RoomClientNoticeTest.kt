package org.centraid.android.room

import centraid.core.v1.Envelope
import centraid.core.v1.Event
import centraid.core.v1.FollowResponse
import centraid.core.v1.Response
import centraid.core.v1.Room
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomLoading
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomResponse
import centraid.core.v1.RoomShown
import centraid.core.v1.ShareInFate
import centraid.core.v1.ShareInItem
import centraid.core.v1.ShareInResponse
import java.nio.file.Files
import org.centraid.android.share.ShareInboxWriter
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellStoreRead
import org.centraid.android.kit.KitWords
import org.centraid.core.CoreFailure
import org.centraid.core.CoreOutcome
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RoomClientNoticeTest {
    @Test
    fun theFirstShareWaitsForTheOpenVaultAndIsDrainedOnce() = runTest {
        val inbox = Files.createTempDirectory("pending-share").toFile()
        try {
            val item = ShareInboxWriter.writeTextOrUrl(inbox, "Cold launch")
            var calls = 0
            var revision = 0L
            var room = Room(key = "welcome", ready = RoomReady())
            val client = RoomClient({ envelope ->
                val response = if (envelope.request?.share_in != null) {
                    calls++
                    assertTrue(item.deleteRecursively())
                    Response(share_in = ShareInResponse())
                } else {
                    val shown = RoomShown(tab = "home", instance = 1, revision = ++revision, room = room)
                    Response(room = RoomResponse(shown = listOf(shown)))
                }
                CoreOutcome.Answered(Envelope(response = response))
            }, this)
            client.requestShareInboxDrain(inbox)
            client.open("home")
            runCurrent()
            assertEquals(0, calls)
            room = Room(key = "home", kind = RoomKind.ROOM_KIND_HOME, loading = RoomLoading())
            client.open("home")
            client.requestShareInboxDrain(inbox)
            runCurrent()
            assertEquals(0, calls)
            room = room.copy(loading = null, ready = RoomReady())
            client.open("home")
            client.open("home")
            runCurrent()
            assertEquals(1, calls)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun shareNoticesUseTheBatchSentenceEvenWhenTheSameItemsRemain() = runTest {
        val inbox = Files.createTempDirectory("share-errors").toFile()
        try {
            val item = ShareInboxWriter.writeTextOrUrl(inbox, "One batch")
            val kept = ShareInItem(uuid = item.name, fate = ShareInFate.SHARE_IN_FATE_KEPT, detail = "Already reported")
            var batch = ShareInResponse(items = listOf(kept), notice = "Contacts added\nMissing calendar")
            val home = Room(kind = RoomKind.ROOM_KIND_HOME, ready = RoomReady())
            val shown = RoomShown(tab = "home", instance = 1, revision = 1, room = home)
            var requests = 0
            val client = RoomClient({ envelope ->
                val response = if (envelope.request?.share_in != null) {
                    requests++
                    Response(share_in = batch)
                } else {
                    Response(room = RoomResponse(shown = listOf(shown)))
                }
                CoreOutcome.Answered(Envelope(response = response))
            }, this)
            client.open("home")
            client.requestShareInboxDrain(inbox)
            runCurrent()
            val first = requireNotNull(client.notice.value)
            assertEquals(batch.notice, first.sentence)
            batch = batch.copy(notice = "")
            client.requestShareInboxDrain(inbox)
            runCurrent()
            assertEquals(2, requests)
            assertEquals(first, client.notice.value)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun workThePhoneDoesByItselfIsNeverSaidOverThePage() = runTest {
        val declined = CoreOutcome.Answered(
            Envelope(response = Response(follow = FollowResponse(declined = true, sentence = "Couldn’t save that."))),
        )
        for (answer in listOf(declined, CoreOutcome.Failed(CoreFailure.Closed))) {
            val events = MutableSharedFlow<Event>(extraBufferCapacity = 4)
            var asked = 0
            val client = RoomClient(events, {
                asked += 1
                answer
            }, this)
            val attached = client.attach()
            events.emit(Event(effect = ShellEffect(effect_id = 4, store_read = ShellStoreRead(system = "contacts"))))
            runCurrent()
            client.background()
            client.foreground()
            client.scrolled(1, "note/1", 0)
            client.reportDeviceFacts(centraid.core.v1.AssistFacts(), reduceMotion = false, "", "")
            advanceUntilIdle()
            assertEquals(5, asked)
            assertNull(client.notice.value)
            attached.cancel()
        }
    }

    @Test
    fun anActTheCoreRefusedIsSaidUntilTheNextOne() = runTest {
        var refuses = true
        val client = RoomClient({
            if (refuses) CoreOutcome.Failed(CoreFailure.Closed) else CoreOutcome.Answered(Envelope(response = Response(room = RoomResponse())))
        }, this)
        client.tap(1, "note/new")
        val first = client.notice.value!!
        assertEquals(KitWords.CORE_REQUEST_FAILED, first.sentence)
        client.tap(1, "note/new")
        assertNotEquals("a second refusal is a line of its own", first.seq, client.notice.value!!.seq)
        refuses = false
        client.tap(1, "note/new")
        assertNull(client.notice.value)
    }

    @Test
    fun appearanceDeletionAndMalformedValuesReturnToTheValidSystemDefault() {
        assertEquals(RoomClient.APPEARANCE_SYSTEM, appearanceValue(found = false, json = ""))
        assertEquals(RoomClient.APPEARANCE_DARK, appearanceValue(found = true, json = "{\"value\":\"dark\"}"))
        assertEquals(RoomClient.APPEARANCE_SYSTEM, appearanceValue(found = true, json = "{\"value\":\"sepia\"}"))
        assertEquals(RoomClient.APPEARANCE_SYSTEM, appearanceValue(found = true, json = "not-json"))
    }
}
