package org.centraid.android.glance

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import org.centraid.android.MainActivity
import org.centraid.android.R
import org.centraid.design.KitWords

internal object QuickAddShortcut {
    const val ID: String = "centraid.quick-add-reminder"

    fun refresh(context: Context, owner: String) {
        val held = ShortcutManagerCompat.getDynamicShortcuts(context)
        if (owner.isEmpty()) {
            if (held.any { it.id == ID }) ShortcutManagerCompat.removeDynamicShortcuts(context, listOf(ID))
            return
        }
        val url = Uri.parse("centraid://open/task/new").buildUpon().appendQueryParameter("owner_vault_id", owner).build()
        if (held.any { it.id == ID && it.intent.data == url }) return
        val shortcut = ShortcutInfoCompat.Builder(context, ID)
            .setShortLabel(KitWords.REMINDERS_QUICK_ADD)
            .setLongLabel(KitWords.REMINDERS_QUICK_ADD)
            .setIcon(IconCompat.createWithResource(context, R.drawable.glance_shortcut_add))
            .setIntent(
                Intent(Intent.ACTION_VIEW, url, context, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP),
            )
            .build()
        ShortcutManagerCompat.setDynamicShortcuts(context, held.filterNot { it.id == ID } + shortcut)
    }
}
