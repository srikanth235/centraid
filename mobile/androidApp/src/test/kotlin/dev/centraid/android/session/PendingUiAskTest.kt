package dev.centraid.android.session

import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Test

class PendingUiAskTest {
    @Test
    fun theSessionOwnedAskAcceptsAResultFromTheRecreatedActivityHost() = runBlocking {
        val asks = UiEffectAsks()
        val launched = async { asks.file.ask { /* ActivityResult launcher was started. */ } }
        yield()
        // A newly composed HostScreenEffects gets the same session registry and its launcher
        // callback answers this pending request after Android recreates the Activity.
        asks.file.answer(null)

        assertEquals(null, launched.await())
    }

    @Test
    fun recreatedHostCannotDeliverTheSamePendingEffectTwice() = runBlocking {
        val asks = UiEffectAsks()
        var launches = 0
        val pending = async { asks.permission.ask { launches += 1 } }
        yield()

        // The first Activity is gone; the replacement host answers the session-owned ask.
        asks.permission.answer(true)
        // A late duplicate callback from the old host has no pending consumer to complete.
        asks.permission.answer(false)

        assertEquals(true, pending.await())
        assertEquals(1, launches)
    }

    @Test
    fun overlappingRequestsWaitUntilTheCurrentNativePromptHasAnAnswer() = runBlocking {
        val ask = PendingUiAsk<Boolean>()
        var launches = 0
        val first = async { ask.ask { launches++ } }
        val second = async { ask.ask { launches++ } }
        yield()

        assertEquals(1, launches)
        ask.answer(true)
        assertEquals(true, first.await())
        yield()
        assertEquals(2, launches)
        ask.answer(false)
        assertEquals(false, second.await())
    }
}
