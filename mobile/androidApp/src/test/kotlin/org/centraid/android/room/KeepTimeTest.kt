package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.LocalLifecycleOwner
import centraid.core.v1.Envelope
import centraid.core.v1.Response
import centraid.core.v1.Room
import centraid.core.v1.RoomResponse
import centraid.core.v1.RoomShown
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.centraid.core.CoreOutcome
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class KeepTimeTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val asked = mutableListOf<Long>()

    private fun client(scope: CoroutineScope) = RoomClient({ envelope ->
        envelope.request?.room?.send?.takeIf { it.event?.minute != null }?.let { asked += it.instance }
        CoreOutcome.Answered(Envelope(response = Response(room = RoomResponse())))
    }, scope)

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun aRoomIsAskedForItsTimesAtOnceAndEachMinuteAfter() = runTest {
        val client = client(backgroundScope)
        client.minuteClock = { 59_900L + testScheduler.currentTime }
        backgroundScope.launch { client.keepTime(1) }
        runCurrent()
        assertEquals(1, asked.size)
        advanceTimeBy(100)
        assertEquals(1, asked.size)
        runCurrent()
        assertEquals(2, asked.size)
        repeat(2) { advanceTimeBy(60_001) }
        assertEquals(4, asked.size)
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun aClockJumpDuringARequestCatchesUpOnceThenWaitsForTheNewBoundary() = runTest {
        val client = client(backgroundScope)
        client.minuteClock = { if (asked.isEmpty()) 120_000L else 30_000L + testScheduler.currentTime }
        backgroundScope.launch { client.keepTime(1) }
        runCurrent()
        assertEquals(1, asked.size)
        advanceTimeBy(2)
        assertEquals(2, asked.size)
        advanceTimeBy(29_998)
        assertEquals(2, asked.size)
        runCurrent()
        assertEquals(3, asked.size)
    }

    @Test
    fun onlyARoomInFrontThatTellsTheTimeIsAskedAndOnlyWhileCentraidIsOpen() {
        val owner = object : LifecycleOwner {
            override val lifecycle = LifecycleRegistry(this)
        }
        val client = client(CoroutineScope(Dispatchers.Unconfined))
        client.minuteClock = { rule.mainClock.currentTime }
        var front by mutableStateOf(RoomShown(instance = 1, room = Room(key = "notes")))
        rule.runOnUiThread { owner.lifecycle.currentState = Lifecycle.State.CREATED }
        rule.setContent {
            CompositionLocalProvider(LocalLifecycleOwner provides owner) { KeepTime(client, front) }
        }
        fun move(state: Lifecycle.State) {
            rule.runOnUiThread { owner.lifecycle.currentState = state }
            rule.waitForIdle()
        }
        move(Lifecycle.State.RESUMED)
        assertEquals("a page with no such time", emptyList<Long>(), asked)

        move(Lifecycle.State.CREATED)
        front = RoomShown(instance = 2, room = Room(key = "home", tells_time = true))
        rule.waitForIdle()
        assertEquals("Centraid is not open", emptyList<Long>(), asked)

        move(Lifecycle.State.RESUMED)
        assertEquals(listOf(2L), asked)
        rule.mainClock.advanceTimeBy(60_001)
        assertEquals(listOf(2L, 2L), asked)

        move(Lifecycle.State.CREATED)
        rule.mainClock.advanceTimeBy(180_003)
        assertEquals(listOf(2L, 2L), asked)
    }
}
