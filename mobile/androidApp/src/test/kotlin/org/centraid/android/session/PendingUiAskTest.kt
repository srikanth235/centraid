package org.centraid.android.session

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class PendingUiAskTest {
    @Test
    fun recreatedHostAnswersTheOriginalLaunchExactlyOnce() = runBlocking {
        val ask = PendingUiAsk<String, String?>()
        val pending = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("file") }
        val original = checkNotNull(ask.current.value)
        original.launch { assertEquals("file", it) }

        val recreated = checkNotNull(ask.current.value)
        assertSame(original, recreated)
        recreated.launch { throw AssertionError("repeated native launch") }
        recreated.answer(null)
        original.answer("duplicate")

        assertNull(pending.await())
        assertNull(ask.current.value)
    }

    @Test
    fun lateAnswerAfterCancellationCannotCompleteImmediateRetry() = runBlocking {
        val ask = PendingUiAsk<String, Boolean>()
        val cancelled = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("old") }
        val old = checkNotNull(ask.current.value)
        old.launch { assertEquals("old", it) }
        cancelled.cancelAndJoin()

        val retry = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("new") }
        val current = checkNotNull(ask.current.value)
        current.launch { assertEquals("new", it) }
        old.answer(false)
        assertFalse(retry.isCompleted)
        current.answer(true)
        assertEquals(true, retry.await())
    }

    @Test
    fun cancellationBeforeCompositionPreventsAStaleLaunch() = runBlocking {
        val ask = PendingUiAsk<String, Boolean>()
        val pending = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("cancelled") }
        val stale = checkNotNull(ask.current.value)
        pending.cancelAndJoin()

        stale.launch { throw AssertionError("launched a cancelled request") }
        assertNull(ask.current.value)
    }

    @Test
    fun overlappingRequestsWaitForTheCurrentPromptAndIgnoreItsDuplicateCallback() = runBlocking {
        val ask = PendingUiAsk<String, Boolean>()
        val first = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("a") }
        val original = checkNotNull(ask.current.value)
        original.launch { assertEquals("a", it) }
        val second = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("b") }
        assertSame(original, ask.current.value)

        original.answer(true)
        assertEquals(true, first.await())
        val next = ask.current.filterNotNull().first { it !== original }
        next.launch { assertEquals("b", it) }
        original.answer(true)
        next.answer(false)
        assertEquals(false, second.await())
    }

    @Test
    fun launchFailureReachesTheCallerAndReleasesTheNextPrompt() = runBlocking {
        val ask = PendingUiAsk<String, Boolean>()
        val failure = IllegalStateException("no picker")
        val failed = async(start = CoroutineStart.UNDISPATCHED) {
            try {
                ask.ask("missing")
                throw AssertionError("launcher failure lost")
            } catch (error: IllegalStateException) {
                error
            }
        }
        checkNotNull(ask.current.value).launch { throw failure }
        assertEquals(failure.message, failed.await().message)
        assertNull(ask.current.value)

        val retry = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("available") }
        val current = checkNotNull(ask.current.value)
        current.launch { current.answer(true) }
        assertEquals(true, retry.await())
    }
}
