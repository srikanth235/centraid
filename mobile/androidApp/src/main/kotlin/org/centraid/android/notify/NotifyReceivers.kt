package org.centraid.android.notify

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import centraid.core.v1.NavEvent
import centraid.core.v1.NavSelectTab
import centraid.core.v1.NotificationAnswered
import centraid.core.v1.NotificationVerb
import centraid.core.v1.ShellFact
import org.centraid.android.room.RoomClient
import org.centraid.android.session.AppSession
import org.centraid.core.Screens
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

public class NotifyAlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(Notify.EXTRA_ID) ?: return
        Notify.deliver(context, id)
    }
}

public class NotifyActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(Notify.EXTRA_ID) ?: return
        val verb = intent.getIntExtra(Notify.EXTRA_VERB, 0)
        val entityId = intent.getStringExtra(Notify.EXTRA_ENTITY_ID).orEmpty()
        val reminderId = intent.getStringExtra(Notify.EXTRA_REMINDER_ID).orEmpty()
        val snooze = intent.getStringExtra(Notify.EXTRA_SNOOZE).orEmpty()
        val ownerVaultId = intent.getStringExtra(Notify.EXTRA_OWNER_VAULT_ID).orEmpty()
        val pending = goAsync()
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            try {
                Notify.answer(context, id, verb, entityId, reminderId, snooze, ownerVaultId)
            } finally {
                pending.finish()
            }
        }
    }
}

public class NotifyBootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_TIMEZONE_CHANGED) {
            AppSession.current.value?.let { session ->
                session.scope.launch { session.environment() }
            }
        }
        Notify.rearm(context)
        val pending: PendingResult? = goAsync()
        PlaceWatch.keep(context).invokeOnCompletion { pending?.finish() }
    }
}

internal class NotifyOwner(private val launched: suspend () -> String?) {
    private val refreshLock = Mutex()
    private val owner = MutableStateFlow("")
    val current: String get() = owner.value

    /** The core said there is no vault, which is not the same as no answer. */
    @Volatile
    var none = false
        private set

    suspend fun refresh(): String = refreshLock.withLock { read() }

    suspend fun awaitOwner(): String {
        val ready = refreshLock.withLock { current.ifEmpty { read() } }
        return ready.ifEmpty { owner.first { it.isNotEmpty() } }
    }

    private suspend fun read(): String {
        val found = launched()
        none = found?.isEmpty() == true
        return found.orEmpty().also { owner.value = it }
    }
}

internal object NotifyTaps {
    internal data class OwnedDeepLink(
        val url: String,
        val ownerVaultId: String,
        val notificationId: String,
        val ownerVerified: Boolean = true,
        val ownerBound: Boolean = ownerVaultId.isNotEmpty(),
    )

    private val deepLinks = ArrayDeque<OwnedDeepLink>()
    private val waiting = ArrayDeque<NotificationAnswered>()
    private val delivery = Mutex()

    internal fun mayOpen(tap: OwnedDeepLink, activeVaultOwnerId: String): Boolean = when {
        tap.notificationId.isNotEmpty() ->
            tap.ownerVerified && tap.ownerVaultId.isNotEmpty() && tap.ownerVaultId == activeVaultOwnerId
        tap.ownerBound ->
            tap.ownerVerified && tap.ownerVaultId.isNotEmpty() && tap.ownerVaultId == activeVaultOwnerId
        else -> true
    }

    @Synchronized
    fun note(intent: Intent?) {
        if (intent == null) return
        val openUrl = intent.getStringExtra(Notify.EXTRA_OPEN_URL)
            ?.takeIf { it.isNotBlank() }
            ?: intent.dataString?.takeIf { it.startsWith("centraid://open/") }
        val extraOwner = intent.getStringExtra(Notify.EXTRA_OWNER_VAULT_ID).orEmpty()
        val notificationId = intent.getStringExtra(Notify.EXTRA_ID).orEmpty()
        if (openUrl != null) {
            val urlOwner = runCatching { Uri.parse(openUrl).getQueryParameter("owner_vault_id") }.getOrNull().orEmpty()
            val notification = notificationId.isNotEmpty()
            val ownerVaultId = if (notification) extraOwner else urlOwner.ifEmpty { extraOwner }
            val ownerVerified = !notification || (
                extraOwner.isNotEmpty() && (urlOwner.isEmpty() || urlOwner == extraOwner)
            )
            intent.removeExtra(Notify.EXTRA_OPEN_URL)
            intent.removeExtra(Notify.EXTRA_ID)
            intent.removeExtra(Notify.EXTRA_VERB)
            intent.removeExtra(Notify.EXTRA_OWNER_VAULT_ID)
            if (intent.dataString == openUrl) intent.data = null
            deepLinks.addLast(
                OwnedDeepLink(
                    url = openUrl,
                    ownerVaultId = ownerVaultId,
                    notificationId = notificationId,
                    ownerVerified = ownerVerified,
                    ownerBound = urlOwner.isNotEmpty() || extraOwner.isNotEmpty(),
                ),
            )
            if (notificationId.isNotEmpty()) {
                waiting.addLast(
                    NotificationAnswered(
                        notification_id = notificationId,
                        verb = NotificationVerb.NOTIFICATION_VERB_OPEN,
                        owner_vault_id = ownerVaultId,
                    ),
                )
            }
            return
        }
        val id = intent.getStringExtra(Notify.EXTRA_ID) ?: return
        val verb = intent.getIntExtra(Notify.EXTRA_VERB, 0)
        val ownerVaultId = intent.getStringExtra(Notify.EXTRA_OWNER_VAULT_ID).orEmpty()
        intent.removeExtra(Notify.EXTRA_ID)
        intent.removeExtra(Notify.EXTRA_VERB)
        intent.removeExtra(Notify.EXTRA_OWNER_VAULT_ID)
        waiting.addLast(
            NotificationAnswered(
                notification_id = id,
                verb = NotificationVerb.fromValue(verb) ?: NotificationVerb.NOTIFICATION_VERB_UNSPECIFIED,
                owner_vault_id = ownerVaultId,
            ),
        )
    }

    @Synchronized
    internal fun takeDeepLink(): OwnedDeepLink? = deepLinks.removeFirstOrNull()

    @Synchronized
    private fun nextDeepLink(): OwnedDeepLink? = deepLinks.firstOrNull()

    @Synchronized
    private fun take(): NotificationAnswered? = waiting.removeFirstOrNull()

    internal suspend fun flushLinks(
        rooms: RoomClient,
        owner: NotifyOwner,
        bringHome: suspend () -> Unit,
    ) = delivery.withLock {
        if (nextDeepLink() == null) return@withLock
        rooms.tabs.first { tabs -> tabs[RoomClient.DEFAULT_TAB]?.room?.let { it.loading == null } == true }
        while (true) {
            val tap = nextDeepLink() ?: break
            val activeVaultOwnerId = if (tap.ownerVaultId.isEmpty()) "" else owner.awaitOwner()
            if (mayOpen(tap, activeVaultOwnerId)) {
                bringHome()
                rooms.openDeepLink(tap.url, ownerVaultId = tap.ownerVaultId)
            }
            takeDeepLink()
        }
    }

    suspend fun flush(rooms: RoomClient, screens: Screens, owner: NotifyOwner) {
        flushLinks(rooms, owner) {
            if (screens.navigation.value?.selected_tab != RoomClient.DEFAULT_TAB) {
                screens.navigate(NavEvent(select_tab = NavSelectTab(tab = RoomClient.DEFAULT_TAB)))
            }
        }
        while (true) {
            val tap = take() ?: return
            screens.shellFact(ShellFact(notification_answered = tap))
        }
    }
}
