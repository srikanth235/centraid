package org.centraid.android.notify

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import centraid.core.v1.NotificationAction
import centraid.core.v1.NotificationCategory
import centraid.core.v1.NotificationVerb
import centraid.core.v1.PendingNotification
import centraid.core.v1.ScheduleNotifications
import java.lang.reflect.Proxy
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.ExperimentalCoroutinesApi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class NotifyActionsTest {
    private val doneAction = NotificationAction(
        verb = NotificationVerb.NOTIFICATION_VERB_DONE,
        label = "Done",
    )
    private val snoozeAction = NotificationAction(
        verb = NotificationVerb.NOTIFICATION_VERB_SNOOZE,
        label = "In 10 minutes",
        snooze = "10m",
    )
    private val moreAction = NotificationAction(
        verb = NotificationVerb.NOTIFICATION_VERB_SNOOZE_MORE,
        label = "Snooze…",
    )

    @Test
    fun taskAlertCarriesDoneItsFirstSnoozeAndTheSheet() {
        val app = RuntimeEnvironment.getApplication()
        val categories = listOf(
            NotificationCategory(category_id = "alert.task", actions = listOf(doneAction, snoozeAction, moreAction)),
        )
        val item = PendingNotification(
            notification_id = "alert|r1|2026-11-27T09:00",
            title = "Pay rent",
            body = "Due at 09:00",
            category_id = "alert.task",
            open_url = "centraid://open/task/0193-task",
            entity_id = "0193-task",
            reminder_id = "0193-rem",
            snooze_url = "centraid://open/task/0193-task?owner_vault_id=vault-a&snooze=0193-rem",
            owner_vault_id = "vault-a",
        )
        val notification = Notify.buildNotification(
            app = app,
            item = item,
            record = ScheduleNotifications(all = listOf(item), categories = categories),
        )
        assertEquals(listOf("Done", "In 10 minutes", "Snooze…"), notification.actions.map { it.title.toString() })

        val pressed = shadowOf(notification.actions[1].actionIntent).savedIntent
        assertEquals("0193-rem", pressed.getStringExtra(Notify.EXTRA_REMINDER_ID))
        assertEquals("10m", pressed.getStringExtra(Notify.EXTRA_SNOOZE))
        val sheet = shadowOf(notification.actions[2].actionIntent)
        assertTrue(sheet.isActivityIntent)
        NotifyTaps.note(Intent(sheet.savedIntent))
        val noted = NotifyTaps.takeDeepLink()
        assertEquals(item.snooze_url, noted?.url)
        assertTrue(NotifyTaps.mayOpen(checkNotNull(noted), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(noted, "vault-b"))
    }

    @Test
    fun aDoseCarriesTakenSkipAndTheSheetAndEachPressNamesTheDose() {
        val app = RuntimeEnvironment.getApplication()
        val taken = doneAction.copy(label = "Taken")
        val skip = NotificationAction(verb = NotificationVerb.NOTIFICATION_VERB_SKIP, label = "Skip")
        val item = PendingNotification(
            notification_id = "alert|r7|2026-11-26T08:00",
            title = "A reminder from Health",
            category_id = "alert.medicine",
            entity_id = "0193-medicine",
            reminder_id = "0193-rem-20261126-0800",
            snooze_url = "centraid://open/medicine/0193-medicine?snooze=0193-rem-20261126-0800",
        )
        val notification = Notify.buildNotification(
            app = app,
            item = item,
            record = ScheduleNotifications(
                all = listOf(item),
                categories = listOf(
                    NotificationCategory(category_id = "alert.medicine", actions = listOf(taken, skip, moreAction)),
                ),
            ),
        )
        assertEquals(listOf("Taken", "Skip", "Snooze…"), notification.actions.map { it.title.toString() })
        val presses = notification.actions.take(2).map { shadowOf(it.actionIntent).savedIntent }
        assertEquals(
            listOf(NotificationVerb.NOTIFICATION_VERB_DONE.value, NotificationVerb.NOTIFICATION_VERB_SKIP.value),
            presses.map { it.getIntExtra(Notify.EXTRA_VERB, 0) },
        )
        assertEquals(
            listOf(item.reminder_id, item.reminder_id),
            presses.map { it.getStringExtra(Notify.EXTRA_REMINDER_ID) },
        )
    }

    @Test
    fun twoSnoozesOnOneAlertAreTwoPresses() {
        val app = RuntimeEnvironment.getApplication()
        val item = PendingNotification(notification_id = "alert|r9", title = "Dentist", category_id = "alert.event")
        val later = snoozeAction.copy(label = "Tomorrow morning", snooze = "tomorrow")
        val notification = Notify.buildNotification(
            app = app,
            item = item,
            record = ScheduleNotifications(
                all = listOf(item),
                categories = listOf(
                    NotificationCategory(category_id = "alert.event", actions = listOf(snoozeAction, later)),
                ),
            ),
        )
        assertEquals(
            listOf("10m", "tomorrow"),
            notification.actions.map { shadowOf(it.actionIntent).savedIntent.getStringExtra(Notify.EXTRA_SNOOZE) },
        )
    }

    @Test
    fun eventPersonAndLockerAlertsCarrySnoozeOnlyNeverDone() {
        val app = RuntimeEnvironment.getApplication()
        for (kind in listOf("event", "person", "locker_item")) {
            val categoryId = "alert.$kind"
            // Even if a category erroneously includes Done, non-task reminder targets must only expose its snoozes.
            val categories = listOf(
                NotificationCategory(category_id = categoryId, actions = listOf(doneAction, snoozeAction)),
            )
            val item = PendingNotification(
                notification_id = "alert|$kind|2026-11-27T09:00",
                title = "Alert for $kind",
                category_id = categoryId,
                open_url = "centraid://open/$kind/0193-$kind",
                entity_id = "0193-$kind",
            )
            val notification = Notify.buildNotification(
                app = app,
                item = item,
                record = ScheduleNotifications(all = listOf(item), categories = categories),
            )
            assertEquals(
                "kind $kind must only carry Snooze",
                listOf("In 10 minutes"),
                notification.actions.map { it.title.toString() },
            )
        }
    }

    @Test
    fun durableOutboxWriteHappensBeforeBannerCancelAndTriggersReplay() = runBlocking {
        val prefs = RuntimeEnvironment.getApplication()
            .getSharedPreferences("notify-actions-order", Context.MODE_PRIVATE)
        prefs.edit().clear().commit()
        val outbox = NotifyOutbox(prefs)
        val pressedAt = 1_732_680_000_000L
        val order = mutableListOf<String>()
        var replayedPress: NotifyOutbox.Press? = null

        val handled = Notify.answerWith(
            outbox = outbox,
            cancelBanner = { id ->
                assertEquals(id, outbox.pending(nowMs = pressedAt).single().notificationId)
                order += "cancel:$id"
            },
            replay = { press ->
                order += "replay:${press.notificationId}"
                replayedPress = press
            },
            notificationId = "alert|r1|2026-11-27T09:00",
            verb = NotificationVerb.NOTIFICATION_VERB_DONE.value,
            entityId = "0193-task",
            reminderId = "0193-rem",
            atMs = pressedAt,
            ownerVaultId = "vault-a",
        )

        assertTrue(handled)
        assertEquals(
            listOf("cancel:alert|r1|2026-11-27T09:00", "replay:alert|r1|2026-11-27T09:00"),
            order,
        )
        assertEquals("0193-task", replayedPress?.entityId)
        assertEquals("0193-rem", replayedPress?.reminderId)
        assertEquals(NotificationVerb.NOTIFICATION_VERB_DONE.value, replayedPress?.verb)
        assertEquals(pressedAt, replayedPress?.atMs)
        assertEquals("vault-a", replayedPress?.ownerVaultId)
    }

    @Test
    fun failedOutboxWriteSkipsBannerCancelAndReplay() = runBlocking {
        val underlying = RuntimeEnvironment.getApplication()
            .getSharedPreferences("notify-actions-fail", Context.MODE_PRIVATE)
        underlying.edit().clear().commit()
        val failingPrefs = proxy<SharedPreferences>(SharedPreferences::class.java) { method, args ->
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
            } else {
                method.invoke(underlying, *args)
            }
        }
        var cancelled = false
        var replayed = false

        val handled = Notify.answerWith(
            outbox = NotifyOutbox(failingPrefs),
            cancelBanner = { cancelled = true },
            replay = { replayed = true },
            notificationId = "alert|r2|2026-11-27T10:00",
            verb = NotificationVerb.NOTIFICATION_VERB_SNOOZE.value,
            entityId = "0193-event",
        )

        assertFalse(handled)
        assertFalse(cancelled)
        assertFalse(replayed)
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun aReceiverReplayIsBoundedAndLeavesDurablePressPending() = runTest {
        val outbox = NotifyOutbox(
            RuntimeEnvironment.getApplication().getSharedPreferences("notify-bounded-replay", Context.MODE_PRIVATE).apply {
                edit().clear().commit()
            },
        )
        var cancelled = false
        val answer = launch {
            Notify.answerWith(
                outbox = outbox,
                cancelBanner = { cancelled = true },
                replay = { awaitCancellation() },
                notificationId = "alert|vault-a|row",
                verb = NotificationVerb.NOTIFICATION_VERB_DONE.value,
                ownerVaultId = "vault-a",
                replayTimeoutMs = 1L,
            )
        }
        runCurrent()
        assertTrue(cancelled)
        assertEquals(1, outbox.pending().size)
        advanceTimeBy(1L)
        runCurrent()
        assertTrue(answer.isCompleted)
        assertEquals(1, outbox.pending().size)
    }

    @Test
    fun scheduleNotificationsCancelsEveryDeliveredBannerInCancelDeliveredIds() = runBlocking {
        val app = RuntimeEnvironment.getApplication()
        val manager = app.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(Notify.CHANNEL, "Reminders", NotificationManager.IMPORTANCE_DEFAULT),
        )
        val trashed = PendingNotification(notification_id = "alert|trashed|1", title = "Trashed", fire_at_ms = 1L)
        val finished = PendingNotification(notification_id = "alert|finished|2", title = "Finished", fire_at_ms = 1L)
        val keep = PendingNotification(notification_id = "alert|keep|3", title = "Keep", fire_at_ms = 1L)
        val record = ScheduleNotifications(all = listOf(trashed, finished, keep))
        manager.notify(trashed.notification_id, 0, Notify.buildNotification(app, trashed, record))
        manager.notify(finished.notification_id, 0, Notify.buildNotification(app, finished, record))
        manager.notify(keep.notification_id, 0, Notify.buildNotification(app, keep, record))
        assertEquals(
            setOf("alert|trashed|1", "alert|finished|2", "alert|keep|3"),
            manager.activeNotifications.map { it.tag }.toSet(),
        )

        val scheduled = Notify.schedule(
            context = app,
            request = ScheduleNotifications(
                all = emptyList(),
                channel_name = "Reminders",
                backup_channel_name = "Backup",
                cancel_delivered_ids = listOf("alert|trashed|1", "alert|finished|2"),
            ),
            ask = { true },
        )

        assertEquals(listOf("alert|keep|3"), manager.activeNotifications.map { it.tag })
        assertEquals(listOf("alert|keep|3"), scheduled.delivered.map { it.notification_id })
    }

    @Test
    fun tappingNotificationRoutesCentraidOpenDeepLink() {
        val app = RuntimeEnvironment.getApplication()
        val item = PendingNotification(
            notification_id = "alert|r3|2026-11-27T11:00",
            title = "Dentist",
            open_url = "centraid://open/event/0193-event-1?owner_vault_id=vault-a",
            entity_id = "0193-event-1",
            owner_vault_id = "vault-a",
        )
        val intent = Notify.contentIntentFor(app, item)
        assertEquals(Intent.ACTION_VIEW, intent.action)
        assertEquals("centraid://open/event/0193-event-1?owner_vault_id=vault-a", intent.dataString)

        NotifyTaps.note(intent)
        val noted = NotifyTaps.takeDeepLink()
        assertEquals("centraid://open/event/0193-event-1?owner_vault_id=vault-a", noted?.url)
        assertEquals("vault-a", noted?.ownerVaultId)
        assertEquals("alert|r3|2026-11-27T11:00", noted?.notificationId)
        assertNull("deep link must be consumed once", NotifyTaps.takeDeepLink())
        assertEquals("centraid://open/event/0193-event-1?owner_vault_id=vault-a", noted?.url)
    }

    private fun <T : Any> proxy(
        type: Class<T>,
        action: (java.lang.reflect.Method, Array<out Any?>) -> Any?,
    ): T = checkNotNull(
        type.cast(
            Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, args ->
                action(method, args.orEmpty())
            },
        ),
    )
}
