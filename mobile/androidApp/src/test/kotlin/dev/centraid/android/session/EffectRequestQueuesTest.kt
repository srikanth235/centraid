package dev.centraid.android.session

import centraid.core.v1.ClipboardClearOwned
import centraid.core.v1.Effect
import centraid.core.v1.EffectRequest
import centraid.core.v1.ScheduleNotifications
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class EffectRequestQueuesTest {
    @Test
    fun lockClearsStayOrderedWhileAnotherEffectIsBlocked() = runTest {
        val blockerStarted = CompletableDeferred<Unit>()
        val releaseBlocker = CompletableDeferred<Unit>()
        val completed = mutableListOf<Long>()
        val queues = EffectRequestQueues(backgroundScope) { request ->
            val effect = request.effect!!
            if (effect.schedule_notifications != null) {
                blockerStarted.complete(Unit)
                releaseBlocker.await()
            }
            completed += request.effect_id
        }

        queues.submit(
            EffectRequest(
                effect_id = 1,
                instance = 41,
                effect = Effect(schedule_notifications = ScheduleNotifications()),
            ),
        )
        runCurrent()
        assertTrue(blockerStarted.isCompleted)

        queues.submit(
            EffectRequest(
                effect_id = 2,
                instance = 41,
                effect = Effect(clipboard_clear_owned = ClipboardClearOwned(vault_id = VAULT)),
            ),
        )
        queues.submit(
            EffectRequest(
                effect_id = 3,
                instance = 7,
                effect = Effect(clipboard_clear_owned = ClipboardClearOwned(vault_id = VAULT)),
            ),
        )
        runCurrent()

        assertEquals(listOf(2L, 3L), completed)
        releaseBlocker.complete(Unit)
        runCurrent()

        assertEquals(listOf(2L, 3L, 1L), completed)
    }

    private companion object {
        const val VAULT = "vault-fixture"
    }
}
