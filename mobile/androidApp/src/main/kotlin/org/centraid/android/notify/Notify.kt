package org.centraid.android.notify

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Log
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import centraid.core.v1.DeliveredNotification
import centraid.core.v1.Envelope
import centraid.core.v1.ErrorCode
import centraid.core.v1.NotificationAction
import centraid.core.v1.NotificationAnswered
import centraid.core.v1.NotificationCategory
import centraid.core.v1.NotificationPermission
import centraid.core.v1.NotificationVerb
import centraid.core.v1.NotificationsScheduled
import centraid.core.v1.NotifyLaunched
import centraid.core.v1.NotifyPress
import centraid.core.v1.NotifyPressOutcome
import centraid.core.v1.NotifyPresses
import centraid.core.v1.NotifyRequest
import centraid.core.v1.PendingNotification
import centraid.core.v1.Request
import centraid.core.v1.ScheduleNotifications
import org.centraid.android.MainActivity
import org.centraid.android.session.AppSession
import org.centraid.core.CentraidCore
import org.centraid.core.CoreFailure
import org.centraid.core.CoreOutcome
import java.util.Locale
import java.util.TimeZone
import kotlinx.coroutines.withTimeoutOrNull

internal object Notify {
    const val CHANNEL: String = "reminders"
    const val BACKUP_CHANNEL: String = "backup-warnings"
    const val EXTRA_ID: String = "org.centraid.notify.ID"
    const val EXTRA_VERB: String = "org.centraid.notify.VERB"
    const val EXTRA_ENTITY_ID: String = "org.centraid.notify.ENTITY_ID"
    const val EXTRA_REMINDER_ID: String = "org.centraid.notify.REMINDER_ID"
    const val EXTRA_SNOOZE: String = "org.centraid.notify.SNOOZE"
    const val EXTRA_OPEN_URL: String = "org.centraid.notify.OPEN_URL"
    const val EXTRA_OWNER_VAULT_ID: String = "org.centraid.notify.OWNER_VAULT_ID"
    const val PENDING_CAP: Int = 50
    const val BUTTON_CAP: Int = 3

    /** Android names no limit of its own, so a place may take any of the slots. */
    const val PLACE_CAP: Int = PENDING_CAP
    internal const val ANSWER_GRACE_MS: Long = 8_000L
    private const val EXTRA_FINGERPRINT: String = "org.centraid.notify.SOURCE_FINGERPRINT"
    private val NON_TASK_TARGET_CATEGORIES: Set<String> = setOf(
        "alert.event",
        "alert.person",
        "alert.locker_item",
        "event",
        "person",
        "locker_item",
    )

    private val performed = NotifyAnswers()

    /** The tag every notification is posted under (with id 0), so one is cancelled by its id alone. */
    private const val SLOT: Int = 0

    /**
     * Perform one `ScheduleNotifications`. [ask] shows the system's permission prompt and says whether
     * it was granted, or null when no activity is up to show it (nothing is then asked or recorded).
     */
    suspend fun schedule(context: Context, request: ScheduleNotifications, ask: suspend () -> Boolean?): NotificationsScheduled {
        val app = context.applicationContext
        val store = NotifyStore(app)
        val manager = NotificationManagerCompat.from(app)
        if (request.owner_vault_id != store.activeOwner()) {
            return NotificationsScheduled(
                delivered = delivered(app, store.activeOwner()),
                location = PlaceWatch.access(app, store.placeAsked()),
            )
        }
        val held = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(app, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        val permission = when (
            NotifyPlan.gate(Build.VERSION.SDK_INT, held, manager.areNotificationsEnabled(), store.asked(), request.ask_permission)
        ) {
            NotifyPlan.Gate.GRANTED -> NotificationPermission.NOTIFICATION_PERMISSION_GRANTED
            NotifyPlan.Gate.DENIED -> NotificationPermission.NOTIFICATION_PERMISSION_DENIED
            NotifyPlan.Gate.NOT_ASKED -> NotificationPermission.NOTIFICATION_PERMISSION_NOT_ASKED
            NotifyPlan.Gate.ASK -> when (val answer = ask()) {
                null -> NotificationPermission.NOTIFICATION_PERMISSION_NOT_ASKED
                else -> {
                    store.markAsked()
                    // A "yes" is a grant (`NotifyPlan.afterAsk`): the OS can lag the answer.
                    if (NotifyPlan.afterAsk(answer) == NotifyPlan.Gate.GRANTED) {
                        NotificationPermission.NOTIFICATION_PERMISSION_GRANTED
                    } else {
                        NotificationPermission.NOTIFICATION_PERMISSION_DENIED
                    }
                }
            }
        }
        val count = when (permission) {
            NotificationPermission.NOTIFICATION_PERMISSION_GRANTED ->
                if (request.owner_vault_id == store.activeOwner()) hold(app, store, manager, request) else 0
            // REFUSED IS QUIET: everything held goes, nothing is scheduled and nothing is said.
            NotificationPermission.NOTIFICATION_PERMISSION_DENIED -> {
                if (request.owner_vault_id == store.activeOwner()) {
                    val held = store.load(request.owner_vault_id).all
                    store.save(ScheduleNotifications(owner_vault_id = request.owner_vault_id))
                    held.forEach { cancel(app, store, manager, it) }
                    delivered(app, request.owner_vault_id).forEach { manager.cancel(it.notification_id, SLOT) }
                }
                0
            }
            else -> 0
        }
        // A terminal acknowledgement retires only the exact durable press it names, even if its
        // original receiver window expired. Bootstrap and unrelated schedules acknowledge nothing.
        val outbox = NotifyOutbox(app)
        request.completed_answers.forEach { answer ->
            outbox.acknowledge(answer)
            performed.complete(answer)
        }
        // WHAT THE PHONE WILL DO WITH WHAT IS HELD: said back so the editor row can say it.
        val channel = manager.getNotificationChannelCompat(CHANNEL)
        val backup = manager.getNotificationChannelCompat(BACKUP_CHANNEL)
        val alarms = app.getSystemService(AlarmManager::class.java)
        val canExact = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && alarms?.canScheduleExactAlarms() == true
        return NotificationsScheduled(
            permission = permission,
            held = count,
            exact_denied = !NotifyPlan.exact(Build.VERSION.SDK_INT, canExact),
            channel_off = channel != null && channel.importance == NotificationManagerCompat.IMPORTANCE_NONE,
            channel_shown = channel?.name?.toString().orEmpty(),
            backup_channel_off = backup != null && backup.importance == NotificationManagerCompat.IMPORTANCE_NONE,
            backup_channel_shown = backup?.name?.toString().orEmpty(),
            delivered = delivered(app, request.owner_vault_id),
            location = PlaceWatch.access(app, store.placeAsked()),
        )
    }

    /** Make the OS hold [request]'s set; how many alarms are pending now. */
    private fun hold(app: Context, store: NotifyStore, manager: NotificationManagerCompat, request: ScheduleNotifications): Int {
        val now = System.currentTimeMillis()
        val owner = request.owner_vault_id
        val recorded = store.load(owner).all
        val showing = showingIds(manager, owner)
        val immediates = request.all.filter { it.immediate }.map { it.notification_id }.toSet()
        val seen = NotifyPlan.rememberedImmediates(immediates, store.seenImmediates(owner), showing.toSet())
        val plan = NotifyPlan.reconcile(
            wanted = request.all,
            live = request.live_ids,
            pending = recorded.filter { !it.immediate }.map { it.notification_id },
            showing = showing,
            nowMs = now,
            explicitIds = request.cancel_delivered_ids,
            seenImmediateIds = seen,
            recorded = recorded,
        )

        manager.createNotificationChannel(
            NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_DEFAULT)
                .setName(request.channel_name)
                .build(),
        )
        manager.createNotificationChannel(
            NotificationChannelCompat.Builder(BACKUP_CHANNEL, NotificationManagerCompat.IMPORTANCE_DEFAULT)
                .setName(request.backup_channel_name)
                .build(),
        )
        val gone = plan.removePending.toSet()
        plan.removeShowing.forEach { manager.cancel(it, SLOT) }

        // THE RECORD FIRST: an alarm that fires the moment it is set finds its words in it.
        val next = request.copy(
            all = NotifyPlan.kept(request.all, now, plan.late),
            categories = request.categories,
            ask_permission = request.ask_permission,
            channel_name = request.channel_name,
            backup_channel_name = request.backup_channel_name,
            live_ids = request.live_ids,
            cancel_delivered_ids = emptyList(),
            completed_answers = emptyList(),
        )
        store.save(next)
        recorded.filter { it.notification_id in gone }.forEach { disarm(app, store, it) }
        plan.schedule.filter { it.place == null }.forEach { arm(app, it.notification_id, it.fire_at_ms) }
        PlaceWatch.keep(app)
        val posted = plan.post.filter { post(app, it, next) }.map { it.notification_id }
        store.rememberImmediates(seen + posted, owner)
        return plan.schedule.size
    }

    /** The ids of the notifications this app has on the screen now, asked of the OS and not remembered. */
    private fun showingIds(manager: NotificationManagerCompat, ownerVaultId: String): List<String> =
        manager.activeNotifications.filter { shown ->
            shown.id == SLOT && shown.notification.extras.getString(EXTRA_OWNER_VAULT_ID).orEmpty() == ownerVaultId
        }.mapNotNull { it.tag }

    /** An alarm fired: the notification it was set for, worded from the record. */
    fun deliver(context: Context, notificationId: String) {
        val app = context.applicationContext
        val store = NotifyStore(app)
        val owner = store.activeOwner()
        if (owner.isEmpty()) return
        val record = store.load(owner)
        val item = record.all.firstOrNull { it.notification_id == notificationId } ?: return
        if (post(app, item, record) && !item.immediate && !store.deliveredTimed(item)) {
            // This is only a rearm cache. A failed disk commit cannot promise no replay after a crash.
            Log.w("Centraid", "notification alarm cache update failed")
        }
    }

    /** The phone crossed the edge of a watched place, which stays watched until Rust drops it. */
    fun crossed(context: Context, notificationId: String, entering: Boolean) {
        val app = context.applicationContext
        val store = NotifyStore(app)
        val record = store.load(store.activeOwner())
        val item = record.all.firstOrNull { it.notification_id == notificationId } ?: return
        val place = item.place ?: return
        if (PlaceWatch.rings(place, entering, store.inside(notificationId))) {
            post(app, item.copy(fire_at_ms = System.currentTimeMillis()), record)
        }
        store.setInside(notificationId, entering)
    }

    /** After a reboot, a change of the clock or the zone or an update: every recorded timed item again; one whose moment passed while the phone was off is said now. */
    fun rearm(context: Context) {
        val app = context.applicationContext
        val store = NotifyStore(app)
        val owner = store.activeOwner()
        if (owner.isEmpty() || !NotificationManagerCompat.from(app).areNotificationsEnabled()) return
        val record = store.load(owner)
        if (record.all.isEmpty()) return
        val now = System.currentTimeMillis()
        val manager = NotificationManagerCompat.from(app)
        // ONE THAT ALREADY SOUNDED (its alarm fired before this broadcast) IS NOT SAID AGAIN.
        val showing = showingIds(manager, owner).toSet()
        val kept = mutableListOf<PendingNotification>()
        for (item in record.all) {
            if (item.immediate || item.place != null) {
                kept += item
                continue
            }
            // READ AGAIN FROM THE WALL CLOCK AND THE ZONE: that is what the member chose.
            val at = NotifyPlan.fireInstant(Build.VERSION.SDK_INT, item)
            if (at > now) {
                arm(app, item.notification_id, at)
                kept += item.copy(fire_at_ms = at)
            } else {
                // MISSED WHILE THE PHONE WAS OFF (#1188, NA7): its moment passed with no alarm to
                // sound it, so it is said now, late. It stays on the screen until Rust says the item
                // is resolved (the next session's `live_ids`), like any delivered reminder.
                cancelAlarm(app, item.notification_id)
                if (item.notification_id !in showing) post(app, item, record)
            }
        }
        store.save(record.copy(all = kept))
    }

    suspend fun answer(
        context: Context,
        notificationId: String,
        verb: Int,
        entityId: String = "",
        reminderId: String = "",
        snooze: String = "",
        ownerVaultId: String = "",
    ): Boolean {
        val app = context.applicationContext
        return answerWith(
            outbox = NotifyOutbox(app),
            cancelBanner = { id -> NotificationManagerCompat.from(app).cancel(id, SLOT) },
            replay = { AppSession.use(app) { open -> open.replayPresses() } },
            notificationId = notificationId,
            verb = verb,
            entityId = entityId,
            reminderId = reminderId,
            snooze = snooze,
            ownerVaultId = ownerVaultId,
        )
    }

    internal suspend fun answerWith(
        outbox: NotifyOutbox,
        cancelBanner: (String) -> Unit,
        replay: suspend (NotifyOutbox.Press) -> Unit,
        notificationId: String,
        verb: Int,
        entityId: String = "",
        reminderId: String = "",
        snooze: String = "",
        atMs: Long = System.currentTimeMillis(),
        ownerVaultId: String = "",
        replayTimeoutMs: Long = ANSWER_GRACE_MS,
    ): Boolean {
        val press = outbox.add(
            notificationId = notificationId,
            verb = verb,
            entityId = entityId,
            reminderId = reminderId,
            snooze = snooze,
            atMs = atMs,
            ownerVaultId = ownerVaultId,
        ) ?: return false
        cancelBanner(notificationId)
        withTimeoutOrNull(replayTimeoutMs) { replay(press) }
        return true
    }

    /** The owner of the vault in front, "" when there is no vault, null when the core did not say. */
    suspend fun launched(context: Context, core: CentraidCore, ask: suspend () -> Boolean?): String? {
        val outcome = core.call(
            Envelope(
                request_id = 0,
                request = Request(
                    notify = NotifyRequest(
                        launched = NotifyLaunched(
                            pending_cap = org.centraid.android.kit.ChatDeviceFacts.debugOverride.pendingCap ?: PENDING_CAP,
                            button_cap = BUTTON_CAP,
                            place_cap = PLACE_CAP,
                            zone = TimeZone.getDefault().id,
                            locale = Locale.getDefault().toLanguageTag(),
                        ),
                    ),
                ),
            ),
        )
        val failure = (outcome as? CoreOutcome.Failed)?.failure
        if ((failure as? CoreFailure.Refused)?.code == ErrorCode.ERROR_CODE_NO_VAULT.value) {
            switchActiveOwner(context.applicationContext, "")
            return ""
        }
        val schedule = (outcome as? CoreOutcome.Answered)?.value?.response?.notify?.schedule ?: return null
        if (!switchActiveOwner(context.applicationContext, schedule.owner_vault_id)) return null
        applyAndReport(context, core, schedule, ask)
        return schedule.owner_vault_id.ifEmpty { null }
    }

    suspend fun applyAndReport(
        context: Context,
        core: CentraidCore,
        request: ScheduleNotifications,
        ask: suspend () -> Boolean?,
    ) {
        val scheduled = schedule(context, request, ask)
        core.call(
            Envelope(
                request_id = 0,
                request = Request(notify = NotifyRequest(scheduled = scheduled)),
            ),
        )
    }

    suspend fun replayPresses(context: Context, core: CentraidCore) {
        val outbox = NotifyOutbox(context)
        val pending = outbox.pending()
        if (pending.isEmpty()) return
        val items = pending.map { press ->
            NotifyPress(
                id = press.pressId,
                verb = NotificationVerb.fromValue(press.verb) ?: NotificationVerb.NOTIFICATION_VERB_UNSPECIFIED,
                entity_id = press.entityId,
                reminder_id = press.reminderId,
                snooze = press.snooze,
                at_ms = press.atMs,
                key = press.pressId,
                owner_vault_id = press.ownerVaultId,
            )
        }
        val outcome = core.call(
            Envelope(
                request_id = 0,
                request = Request(notify = NotifyRequest(presses = NotifyPresses(items = items))),
            ),
        )
        val response = (outcome as? CoreOutcome.Answered)?.value?.response?.notify ?: return
        val submitted = pending.associateBy(NotifyOutbox.Press::pressId)
        response.results.forEach { result ->
            val original = submitted[result.id] ?: return@forEach
            if (result.owner_vault_id != original.ownerVaultId) return@forEach
            when (result.outcome) {
                NotifyPressOutcome.NOTIFY_PRESS_OUTCOME_APPLIED,
                NotifyPressOutcome.NOTIFY_PRESS_OUTCOME_ALREADY,
                NotifyPressOutcome.NOTIFY_PRESS_OUTCOME_EXPIRED,
                NotifyPressOutcome.NOTIFY_PRESS_OUTCOME_WRONG_VAULT,
                -> outbox.remove(result.id)
                else -> Unit
            }
        }
        response.schedule?.let { updated ->
            applyAndReport(context, core, updated) { null }
        }
    }

    private fun cancel(app: Context, store: NotifyStore, manager: NotificationManagerCompat, item: PendingNotification) {
        disarm(app, store, item)
        manager.cancel(item.notification_id, SLOT)
    }

    private fun disarm(app: Context, store: NotifyStore, item: PendingNotification) =
        if (item.place == null) cancelAlarm(app, item.notification_id) else PlaceWatch.release(app, store, item.notification_id)

    private fun switchActiveOwner(context: Context, nextOwner: String): Boolean {
        val store = NotifyStore(context)
        val previous = store.activeOwner()
        if (previous == nextOwner) return true
        val manager = NotificationManagerCompat.from(context)
        val switched = store.setActiveOwner(nextOwner)
        store.load(previous).all.forEach { cancel(context, store, manager, it) }
        delivered(context, previous).forEach { manager.cancel(it.notification_id, SLOT) }
        return switched
    }

    private fun arm(app: Context, notificationId: String, atMs: Long) {
        val alarms = app.getSystemService(AlarmManager::class.java) ?: return
        val intent = alarmIntent(app, notificationId)
        val canExact = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && alarms.canScheduleExactAlarms()
        if (NotifyPlan.exact(Build.VERSION.SDK_INT, canExact)) {
            try {
                alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, intent)
                return
            } catch (_: SecurityException) {
                // THE GRANT WAS TAKEN BACK BETWEEN THE ASK AND THE SET: the inexact alarm below.
            }
        }
        alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, intent)
    }

    private fun cancelAlarm(app: Context, notificationId: String) {
        val intent = alarmIntent(app, notificationId)
        app.getSystemService(AlarmManager::class.java)?.cancel(intent)
        intent.cancel()
    }

    private fun alarmIntent(app: Context, notificationId: String): PendingIntent =
        PendingIntent.getBroadcast(
            app,
            NotifyPlan.requestCode(notificationId),
            Intent(app, NotifyAlarmReceiver::class.java).setData(uriOf("alarm", notificationId, "")).putExtra(EXTRA_ID, notificationId),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

    /** A data URI makes each (id, verb) its own PendingIntent: extras do not tell two intents apart. */
    internal fun uriOf(kind: String, notificationId: String, verb: String): Uri =
        Uri.Builder().scheme("centraid-notify").authority(kind).appendPath(notificationId).appendPath(verb).build()

    internal fun actionsFor(
        item: PendingNotification,
        categories: List<NotificationCategory>,
    ): List<NotificationAction> {
        if (item.category_id.isEmpty()) return emptyList()
        val actions = categories.firstOrNull { it.category_id == item.category_id }?.actions.orEmpty()
        return if (item.category_id in NON_TASK_TARGET_CATEGORIES) {
            actions.filter { it.verb != NotificationVerb.NOTIFICATION_VERB_DONE }
        } else {
            actions
        }
    }

    internal fun contentIntentFor(app: Context, item: PendingNotification): Intent =
        if (item.open_url.isNotEmpty()) {
            Intent(Intent.ACTION_VIEW, Uri.parse(item.open_url), app, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                .putExtra(EXTRA_OPEN_URL, item.open_url)
                .putExtra(EXTRA_ID, item.notification_id)
                .putExtra(EXTRA_OWNER_VAULT_ID, item.owner_vault_id)
                .putExtra(EXTRA_VERB, NotificationVerb.NOTIFICATION_VERB_OPEN.value)
        } else {
            Intent(app, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                .setData(uriOf("open", item.notification_id, ""))
                .putExtra(EXTRA_ID, item.notification_id)
                .putExtra(EXTRA_OWNER_VAULT_ID, item.owner_vault_id)
                .putExtra(EXTRA_VERB, NotificationVerb.NOTIFICATION_VERB_OPEN.value)
        }

    /** The alert stays up behind the sheet: closing the sheet without choosing must not lose it. */
    internal fun snoozeSheetIntentFor(app: Context, item: PendingNotification): Intent =
        Intent(Intent.ACTION_VIEW, Uri.parse(item.snooze_url), app, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)

    internal fun buildNotification(app: Context, item: PendingNotification, record: ScheduleNotifications): Notification {
        val open = PendingIntent.getActivity(
            app,
            NotifyPlan.requestCode(item.notification_id),
            contentIntentFor(app, item),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val backupWarning = item.channel_id == "backup"
        val builder = NotificationCompat.Builder(app, if (backupWarning) BACKUP_CHANNEL else CHANNEL)
            .setSmallIcon(org.centraid.android.R.drawable.ic_stat_centraid)
            .setContentTitle(item.title)
            .setContentText(item.body)
            .setWhen(item.fire_at_ms)
            .setCategory(if (backupWarning) NotificationCompat.CATEGORY_STATUS else NotificationCompat.CATEGORY_REMINDER)
            .setAutoCancel(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setContentIntent(open)
            .addExtras(Bundle().apply {
                putString(EXTRA_FINGERPRINT, item.source_fingerprint)
                putString(EXTRA_OWNER_VAULT_ID, item.owner_vault_id)
            })
        if (item.thread_id.isNotEmpty()) builder.setGroup(item.thread_id)
        actionsFor(item, record.categories).forEach { action ->
            val answered = if (action.verb == NotificationVerb.NOTIFICATION_VERB_SNOOZE_MORE) {
                PendingIntent.getActivity(
                    app,
                    NotifyPlan.requestCode(item.notification_id + "#more"),
                    snoozeSheetIntentFor(app, item),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            } else {
                val pressed = "${action.verb.value}${action.snooze}"
                PendingIntent.getBroadcast(
                    app,
                    NotifyPlan.requestCode(item.notification_id + "#" + pressed),
                    Intent(app, NotifyActionReceiver::class.java)
                        .setData(uriOf("verb", item.notification_id, pressed))
                        .putExtra(EXTRA_ID, item.notification_id)
                        .putExtra(EXTRA_VERB, action.verb.value)
                        .putExtra(EXTRA_ENTITY_ID, item.entity_id)
                        .putExtra(EXTRA_REMINDER_ID, item.reminder_id)
                        .putExtra(EXTRA_SNOOZE, action.snooze)
                        .putExtra(EXTRA_OWNER_VAULT_ID, item.owner_vault_id),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            }
            builder.addAction(
                NotificationCompat.Action.Builder(0, action.label, answered).setAuthenticationRequired(false).build(),
            )
        }
        return builder.build()
    }

    @SuppressLint("MissingPermission") // `areNotificationsEnabled` is checked first: no grant, nothing posted.
    private fun post(app: Context, item: PendingNotification, record: ScheduleNotifications): Boolean {
        val manager = NotificationManagerCompat.from(app)
        if (!manager.areNotificationsEnabled()) return false
        manager.notify(item.notification_id, SLOT, buildNotification(app, item, record))
        return true
    }

    private fun delivered(app: Context, ownerVaultId: String): List<DeliveredNotification> =
        app.getSystemService(NotificationManager::class.java)?.activeNotifications.orEmpty()
            .filter { it.id == SLOT && it.tag != null }
            .mapNotNull { shown ->
                val id = shown.tag ?: return@mapNotNull null
                val owner = shown.notification.extras.getString(EXTRA_OWNER_VAULT_ID).orEmpty()
                if (owner != ownerVaultId) return@mapNotNull null
                if (
                    !id.startsWith("alert|") &&
                    !id.startsWith("task|") &&
                    !id.startsWith("event|") &&
                    !id.startsWith("receipt|") &&
                    !id.startsWith("paused|")
                ) {
                    return@mapNotNull null
                }
                DeliveredNotification(
                    notification_id = id,
                    source_fingerprint = shown.notification.extras.getString(EXTRA_FINGERPRINT).orEmpty(),
                    owner_vault_id = owner,
                )
            }
}
