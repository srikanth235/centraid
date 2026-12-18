package dev.centraid.android.notify

import android.content.Context
import android.content.SharedPreferences
import centraid.core.v1.NotificationAnswered
import centraid.core.v1.NotificationVerb
import java.lang.reflect.Proxy
import java.util.concurrent.CyclicBarrier
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class NotifyOutboxTest {
    private fun prefs(name: String): SharedPreferences =
        RuntimeEnvironment.getApplication().getSharedPreferences(name, Context.MODE_PRIVATE).apply {
            edit().clear().commit()
        }

    @Test
    fun onlyTheExactTerminalTripleRetiresAPress() {
        val store = NotifyOutbox(prefs("notify-exact-ack"))
        val verb = NotificationVerb.NOTIFICATION_VERB_OPEN
        store.add("task|a", verb.value, "press-a")
        store.add("task|a", verb.value, "press-b")
        val answer = NotificationAnswered(notification_id = "task|a", verb = verb, press_id = "press-a")
        store.acknowledge(answer.copy(notification_id = "task|other"))
        store.acknowledge(answer.copy(verb = NotificationVerb.NOTIFICATION_VERB_UNSPECIFIED))
        store.acknowledge(answer.copy(press_id = "unrelated"))
        assertEquals(setOf("press-a", "press-b"), store.pending().map { it.pressId }.toSet())
        store.acknowledge(answer)
        assertEquals(listOf("press-b"), store.pending().map { it.pressId })
        store.acknowledge(answer)
        assertEquals(listOf("press-b"), store.pending().map { it.pressId })
    }

    @Test
    fun pressRetainsVaultOwnerAcrossOutboxRecreationAndUnboundRowsStayUnbound() {
        val preferences = prefs("notify-vault-owner")
        val first = NotifyOutbox(preferences)
        val now = 1_796_000_000_000L
        first.add("alert|unbound", 1, "unbound", atMs = now)
        first.add("alert|owned", 1, "owned", atMs = now, ownerVaultId = "vault-a")

        val raw = preferences.getString(NotifyOutbox.ITEMS, null)!!
        assertEquals(NotifyOutbox.VERSION, JSONObject(raw).getInt("v"))

        val restored = NotifyOutbox(preferences).pending(nowMs = now)
        assertNull(restored.single { it.pressId == "unbound" }.ownerVaultId.takeIf(String::isNotEmpty))
        assertEquals("vault-a", restored.single { it.pressId == "owned" }.ownerVaultId)
    }

    @Test
    fun pressOwnerEchoMustMatchTheSavedOwnerBeforeAcknowledgement() {
        val store = NotifyOutbox(prefs("notify-vault-ack"))
        store.add("alert|a", 1, "press-a", ownerVaultId = "vault-a")
        val answer = NotificationAnswered(notification_id = "alert|a", verb = NotificationVerb.NOTIFICATION_VERB_OPEN, press_id = "press-a")
        store.acknowledge(answer)
        assertEquals("vault-a", store.pending().single().ownerVaultId)
        store.acknowledge(answer.copy(owner_vault_id = "vault-b"))
        assertEquals("vault-a", store.pending().single().ownerVaultId)
        store.acknowledge(answer.copy(owner_vault_id = "vault-a"))
        assertTrue(store.pending().isEmpty())
    }

    @Test
    fun outboxEnforcesCapAndTtlWhilePreservingClockRollbackTimestamps() {
        val store = NotifyOutbox(prefs("notify-bounds"))
        val base = 1_796_000_000_000L
        store.add("task|expired", 1, "expired", atMs = base - NotifyOutbox.RETENTION_MS - 1L, nowMs = base - NotifyOutbox.RETENTION_MS - 1L)
        store.add("task|edge", 1, "edge", atMs = base - NotifyOutbox.RETENTION_MS, nowMs = base)
        store.add("task|future", 1, "future", atMs = base + 3_600_000L, nowMs = base)

        val afterTtl = store.pending(nowMs = base)
        assertEquals(setOf("edge", "future"), afterTtl.map { it.pressId }.toSet())

        val capped = NotifyOutbox(prefs("notify-cap"))
        for (index in 1..(NotifyOutbox.MAX_PENDING + 10)) {
            capped.add("task|$index", 1, "p-${index.toString().padStart(3, '0')}", atMs = base + index, nowMs = base + index)
        }
        val kept = capped.pending(nowMs = base + NotifyOutbox.MAX_PENDING + 10)
        assertEquals(NotifyOutbox.MAX_PENDING, kept.size)
        assertEquals("p-011", kept.first().pressId)
        assertEquals("p-${NotifyOutbox.MAX_PENDING + 10}", kept.last().pressId)
    }

    @Test
    fun malformedOrUnsupportedRecordsCannotBeReplacedByANewPress() {
        val preferences = prefs("notify-malformed")
        val store = NotifyOutbox(preferences)
        for (raw in listOf(
            """{"v":${NotifyOutbox.VERSION + 1},"items":[]}""",
            """{"v":${NotifyOutbox.VERSION},"items":[{}]}""",
            "{",
        )) {
            preferences.edit().putString(NotifyOutbox.ITEMS, raw).commit()
            assertTrue(store.pending().isEmpty())
            assertNull(store.add("task|a", 1, "new"))
            assertEquals(raw, preferences.getString(NotifyOutbox.ITEMS, null))
        }
    }

    @Test
    fun independentReceiversPreserveNewPressesDuringAcknowledgement() {
        val preferences = prefs("notify-concurrent")
        val first = NotifyOutbox(preferences)
        val second = NotifyOutbox(preferences)
        val verb = NotificationVerb.NOTIFICATION_VERB_OPEN
        first.add("task|a", verb.value, "old")
        val start = CyclicBarrier(2)
        val workers = Executors.newFixedThreadPool(2)
        try {
            val adding = workers.submit {
                start.await(5, TimeUnit.SECONDS)
                checkNotNull(first.add("task|b", verb.value, "new"))
            }
            val retiring = workers.submit {
                start.await(5, TimeUnit.SECONDS)
                second.acknowledge(NotificationAnswered(notification_id = "task|a", verb = verb, press_id = "old"))
            }
            adding.get(10, TimeUnit.SECONDS)
            retiring.get(10, TimeUnit.SECONDS)
            assertEquals(listOf("new"), first.pending().map { it.pressId })
        } finally {
            workers.shutdownNow()
        }
    }

    @Test
    fun failedPersistenceDoesNotAuthorizeBannerDismissalOrDelivery() {
        val underlying = prefs("notify-failed-write")
        val refused = proxy<SharedPreferences>(SharedPreferences::class.java) { method, args ->
            if (method.name == "edit") {
                val editor = underlying.edit()
                lateinit var wrapped: SharedPreferences.Editor
                wrapped = proxy(SharedPreferences.Editor::class.java) { edit, editArgs ->
                    if (edit.name == "commit") false else {
                        val result = edit.invoke(editor, *editArgs)
                        if (result is SharedPreferences.Editor) wrapped else result
                    }
                }
                wrapped
            } else method.invoke(underlying, *args)
        }
        assertNull(NotifyOutbox(refused).add("task|a", 1, "failed"))
        assertEquals(emptyList<NotifyOutbox.Press>(), NotifyOutbox(underlying).pending())
    }

    private fun <T : Any> proxy(type: Class<T>, action: (java.lang.reflect.Method, Array<out Any?>) -> Any?): T =
        checkNotNull(type.cast(Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, args -> action(method, args.orEmpty()) }))
}
