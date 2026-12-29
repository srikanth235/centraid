package org.centraid.android.notify

import centraid.core.v1.NotificationAction
import centraid.core.v1.NotificationAnswered
import centraid.core.v1.NotificationCategory
import centraid.core.v1.NotificationVerb
import centraid.core.v1.PendingNotification
import centraid.core.v1.PendingPlace
import centraid.core.v1.ScheduleNotifications
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class NotifyCacheTest {
    private val hash = "a".repeat(64)

    @Test
    fun versionedJsonRoundTripsFullSchedule() {
        val record = ScheduleNotifications(
            all = listOf(
                PendingNotification(
                    notification_id = "task|1",
                    fire_local = "2026-11-30T09:00",
                    follows_device_zone = true,
                    zone = "America/Los_Angeles",
                    fire_at_ms = 1_796_058_000_000L,
                    title = "Pay rent",
                    body = "Due today",
                    category_id = "task",
                    thread_id = "agenda",
                    immediate = false,
                    channel_id = "backup",
                    source_fingerprint = hash,
                    open_url = "centraid://open/task/1",
                    entity_id = "task-1",
                    reminder_id = "reminder-1",
                    snooze_url = "centraid://open/task/1?snooze=reminder-1",
                    owner_vault_id = "vault-a",
                    place = PendingPlace(lat = 12.97, lon = 77.59, radius_m = 150.0, leave = true),
                ),
            ),
            categories = listOf(
                NotificationCategory(
                    category_id = "task",
                    actions = listOf(
                        NotificationAction(verb = NotificationVerb.NOTIFICATION_VERB_DONE, label = "Done"),
                        NotificationAction(verb = NotificationVerb.NOTIFICATION_VERB_SNOOZE, label = "In 10 minutes", snooze = "10m"),
                    ),
                ),
            ),
            ask_permission = true,
            channel_name = "Reminders",
            live_ids = listOf("task|live"),
            backup_channel_name = "Backup warnings",
            completed_answers = listOf(
                NotificationAnswered(
                    notification_id = "task|done",
                    verb = NotificationVerb.NOTIFICATION_VERB_DONE,
                    press_id = "press-1",
                    owner_vault_id = "vault-a",
                ),
            ),
            cancel_delivered_ids = listOf("task|old"),
            owner_vault_id = "vault-a",
        )
        val encoded = NotifyCache.encode(record)
        assertEquals(NotifyCache.VERSION, JSONObject(encoded).getInt("v"))
        assertEquals(record, NotifyCache.decode(encoded))
        val previous = JSONObject(encoded)
        previous.getJSONArray("all").getJSONObject(0).remove("follows_device_zone")
        assertEquals(false, NotifyCache.decode(previous.toString())?.all?.single()?.follows_device_zone)
    }

    @Test
    fun emptyScheduleRoundTrips() {
        val empty = ScheduleNotifications()
        assertEquals(empty, NotifyCache.decode(NotifyCache.encode(empty)))
    }

    @Test
    fun malformedOrUnknownVersionCacheReturnsNull() {
        assertNull(NotifyCache.decode(""))
        assertNull(NotifyCache.decode("{"))
        assertNull(NotifyCache.decode("Cg=="))
        assertNull(NotifyCache.decode("""{"v":0}"""))
        assertNull(NotifyCache.decode("""{"v":${NotifyCache.VERSION + 1}}"""))
    }
}
