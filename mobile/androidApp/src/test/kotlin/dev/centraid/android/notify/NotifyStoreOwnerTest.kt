package dev.centraid.android.notify

import android.content.Context
import centraid.core.v1.PendingNotification
import centraid.core.v1.ScheduleNotifications
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class NotifyStoreOwnerTest {
    @Test
    fun schedulesAndImmediateReceiptMemoryStayPartitionedAcrossVaults() {
        val prefs = RuntimeEnvironment.getApplication()
            .getSharedPreferences("notify-owner-partition", Context.MODE_PRIVATE)
        prefs.edit().clear().commit()
        val store = NotifyStore(RuntimeEnvironment.getApplication())
        store.save(ScheduleNotifications(
            owner_vault_id = "vault-a",
            all = listOf(PendingNotification(notification_id = "a:item", owner_vault_id = "vault-a")),
        ))
        store.save(ScheduleNotifications(
            owner_vault_id = "vault-b",
            all = listOf(PendingNotification(notification_id = "b:item", owner_vault_id = "vault-b")),
        ))
        store.rememberImmediates(setOf("a:receipt"), "vault-a")

        assertEquals(listOf("a:item"), store.load("vault-a").all.map { it.notification_id })
        assertEquals(listOf("b:item"), store.load("vault-b").all.map { it.notification_id })
        assertEquals(setOf("a:receipt"), store.seenImmediates("vault-a"))
        assertEquals(emptySet<String>(), store.seenImmediates("vault-b"))
        assertEquals(setOf("vault-a", "vault-b"), store.loadAll().map { it.owner_vault_id }.toSet())
    }
}
