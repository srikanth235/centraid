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
import kotlinx.coroutines.launch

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
        val dateId = intent.getStringExtra(Notify.EXTRA_DATE_ID).orEmpty()
        val fieldId = intent.getStringExtra(Notify.EXTRA_FIELD_ID).orEmpty()
        val ownerVaultId = intent.getStringExtra(Notify.EXTRA_OWNER_VAULT_ID).orEmpty()
        val pending = goAsync()
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            try {
                Notify.answer(context, id, verb, entityId, dateId, fieldId, ownerVaultId)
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
    private fun take(): NotificationAnswered? = waiting.removeFirstOrNull()

    suspend fun flush(rooms: RoomClient, screens: Screens, activeVaultOwnerId: String) {
        while (true) {
            val tap = takeDeepLink() ?: break
            if (mayOpen(tap, activeVaultOwnerId)) {
                // Rooms draw under the Backup place, so one opened from there needs Home in front.
                screens.navigate(NavEvent(select_tab = NavSelectTab(tab = "home")))
                rooms.openDeepLink(tap.url, ownerVaultId = tap.ownerVaultId)
            }
        }
        while (true) {
            val tap = take() ?: return
            screens.shellFact(ShellFact(notification_answered = tap))
        }
    }
}
