package org.centraid.android.glance

import android.appwidget.AppWidgetProvider
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.activity.ComponentActivity
import androidx.lifecycle.lifecycleScope
import centraid.core.v1.MemberWidgetChoice
import centraid.core.v1.MemberWidgetRequest
import centraid.core.v1.MemberWidgetSize
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.centraid.android.session.AppSession
import org.centraid.design.KitWords
import java.util.concurrent.ConcurrentHashMap

private fun BroadcastReceiver.useWidget(
    context: Context,
    finished: (Boolean) -> Unit = {},
    perform: suspend (AppSession.Open) -> Boolean,
) {
    val pending = goAsync()
    CoroutineScope(Dispatchers.IO).launch {
        try {
            val ok = MemberWidgets.unlocked(context) && runCatching {
                withTimeoutOrNull(8000L) { AppSession.use(context, perform) }
            }.getOrNull() == true
            finished(ok)
        } finally {
            pending.finish()
        }
    }
}

public abstract class YourWidget : AppWidgetProvider() {
    override fun onReceive(context: Context, intent: Intent) {
        MemberWidgets.asked(intent)
        useWidget(context) { session ->
            MemberWidgets.update(context, session, session.notificationOwner.awaitOwner())
            true
        }
    }
}

public class SmallWidget : YourWidget()

public class MediumWidget : YourWidget()

public class LargeWidget : YourWidget()

public class TodayWidget : YourWidget()

public class RemindersWidget : YourWidget()

public class HealthWidget : YourWidget()

public class ConfirmWidget : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val slot = intent.getIntExtra(MemberWidgets.SLOT, 0)
        val owner = intent.getStringExtra(MemberWidgets.OWNER) ?: return
        val id = intent.getStringExtra(MemberWidgets.RECIPE) ?: return
        if (slot <= 0) return
        useWidget(context) { session -> MemberWidgets.bind(context, session, owner, slot, id) }
    }
}

public class WidgetButton : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val token = intent.getStringExtra(MemberWidgets.TOKEN) ?: return
        if (!inFlight.add(token)) return
        useWidget(context, { ok ->
            inFlight.remove(token)
            if (!ok) MemberWidgets.fallback(context, intent)
        }) { session -> MemberWidgets.deliver(context, session, intent, false) }
    }

    private companion object {
        val inFlight = ConcurrentHashMap.newKeySet<String>()
    }
}

public class ChooseWidgetActivity : ComponentActivity() {
    override fun onCreate(state: android.os.Bundle?) {
        super.onCreate(state)
        val slot = intent.getIntExtra(MemberWidgets.SLOT, 0)
        val response = Intent().putExtra(MemberWidgets.SLOT, slot)
        setResult(RESULT_CANCELED, response)
        if (!MemberWidgets.unlocked(this) || slot !in MemberWidgets.chosen(this) ||
            getSystemService(android.app.KeyguardManager::class.java)?.isDeviceLocked == true
        ) return finish()
        window.addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        lifecycleScope.launch {
            val options = withTimeoutOrNull(8000L) {
                AppSession.use(applicationContext) { session ->
                    val owner = session.notificationOwner.awaitOwner()
                    owner to choices(session, owner, MemberWidgets.sizeOf(applicationContext, slot))
                }
            } ?: return@launch finish()
            val (owner, items) = options
            val menu = android.app.AlertDialog.Builder(this@ChooseWidgetActivity, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle(KitWords.WIDGET_CHOOSE)
                .setOnCancelListener { finish() }
            if (items.isEmpty()) {
                menu.setMessage(KitWords.WIDGET_EMPTY).setPositiveButton(android.R.string.ok) { _, _ -> finish() }
            } else {
                val labels = items.map { it.title }.toTypedArray()
                menu.setItems(labels) { _, index ->
                    lifecycleScope.launch {
                        val saved = withTimeoutOrNull(8000L) {
                            AppSession.use(applicationContext) { session ->
                                MemberWidgets.bind(applicationContext, session, owner, slot, items[index].id)
                            }
                        }
                        if (saved == true) setResult(RESULT_OK, response)
                        finish()
                    }
                }
            }
            if (!isFinishing) menu.show()
        }
    }

    private suspend fun choices(session: AppSession.Open, owner: String, size: MemberWidgetSize?): List<MemberWidgetChoice> {
        val list = mutableListOf<MemberWidgetChoice>()
        var cursor = ""
        do {
            val page = session.core.widgetRequest(MemberWidgetRequest(owner_vault_id = owner, choices_after = cursor))
                ?.choices ?: return emptyList()
            if (owner != session.activeVaultOwnerId) return emptyList()
            list += page.items.filter { it.size == size }
            cursor = page.next
        } while (cursor.isNotEmpty())
        return list
    }
}
