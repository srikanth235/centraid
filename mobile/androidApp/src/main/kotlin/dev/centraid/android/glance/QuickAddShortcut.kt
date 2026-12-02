package dev.centraid.android.glance

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import dev.centraid.android.MainActivity
import dev.centraid.android.R
import dev.centraid.design.KitWords

/** Mirrors only Core's current-vault quick-add URL into the launcher's dynamic shortcuts. */
internal object QuickAddShortcut {
    const val ID: String = "centraid.quick-add-reminder"

    fun refresh(context: Context, snapshot: GlanceSnapshot?) {
        val url = snapshot?.quickAddUrl?.takeIf(::isOwnerBoundQuickAddUrl)
        if (url == null) {
            ShortcutManagerCompat.removeDynamicShortcuts(context, listOf(ID))
            return
        }

        val shortcut = ShortcutInfoCompat.Builder(context, ID)
            .setShortLabel(KitWords.REMINDERS_QUICK_ADD)
            .setLongLabel(KitWords.REMINDERS_QUICK_ADD)
            .setIcon(IconCompat.createWithResource(context, R.drawable.glance_shortcut_add))
            .setIntent(
                Intent(Intent.ACTION_VIEW, Uri.parse(url), context, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP),
            )
            .build()
        val others = ShortcutManagerCompat.getDynamicShortcuts(context).filterNot { it.id == ID }
        ShortcutManagerCompat.setDynamicShortcuts(context, others + shortcut)
    }

    private fun isOwnerBoundQuickAddUrl(value: String): Boolean = runCatching {
        val uri = Uri.parse(value)
        uri.scheme == "centraid" && uri.host == "open" &&
            uri.pathSegments == listOf("task", "new") &&
            !uri.getQueryParameter("owner_vault_id").isNullOrBlank()
    }.getOrDefault(false)
}
