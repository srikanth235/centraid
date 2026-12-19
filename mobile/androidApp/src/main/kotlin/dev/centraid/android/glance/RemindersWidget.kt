package dev.centraid.android.glance

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.os.Bundle
import android.widget.RemoteViews
import dev.centraid.android.R
import dev.centraid.design.KitWords

public class RemindersWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, appWidgetIds: IntArray) =
        GlanceWidgets.reload(context)

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, appWidgetId: Int, newOptions: Bundle) =
        GlanceWidgets.reload(context)

    override fun onDeleted(context: Context, appWidgetIds: IntArray) = GlanceWidgets.reschedule(context)

    override fun onDisabled(context: Context) = GlanceWidgets.reschedule(context)

    internal object Draw : GlanceWidgets.Renderer {
        private val ROWS = intArrayOf(R.id.glance_row_0, R.id.glance_row_1, R.id.glance_row_2, R.id.glance_row_3)
        private val TITLES = intArrayOf(R.id.glance_row_title_0, R.id.glance_row_title_1, R.id.glance_row_title_2, R.id.glance_row_title_3)
        private val FLAGS = intArrayOf(R.id.glance_row_flag_0, R.id.glance_row_flag_1, R.id.glance_row_flag_2, R.id.glance_row_flag_3)
        private val DUES = intArrayOf(R.id.glance_row_due_0, R.id.glance_row_due_1, R.id.glance_row_due_2, R.id.glance_row_due_3)
        private val DUES_RED = intArrayOf(R.id.glance_row_due_red_0, R.id.glance_row_due_red_1, R.id.glance_row_due_red_2, R.id.glance_row_due_red_3)

        override fun small(context: Context, snapshot: GlanceSnapshot?, now: Long): RemoteViews {
            val views = RemoteViews(context.packageName, R.layout.glance_reminders_small)
            GlanceWidgets.openUrl(context, null, GlanceWidgets.SLOT_REMINDERS)
                ?.let { views.setOnClickPendingIntent(R.id.glance_root, it) }
            if (snapshot == null) {
                views.setTextViewText(R.id.glance_title, KitWords.REMINDERS_LABEL)
                for (id in intArrayOf(R.id.glance_count, R.id.glance_count_label, R.id.glance_overdue, R.id.glance_flagged)) {
                    views.show(id, false)
                }
                views.setTextViewText(R.id.glance_message, KitWords.OPEN_DAY_PROMPT)
                views.show(R.id.glance_message, true)
                views.describe(R.id.glance_root, KitWords.REMINDERS_LABEL, KitWords.OPEN_DAY_PROMPT)
                return views
            }
            val stale = snapshot.stale(now)
            val message = if (stale) snapshot.staleSentence else snapshot.reminderSummary
            val hasTasks = !stale && snapshot.reminderCount > 0
            views.setTextViewText(R.id.glance_title, KitWords.REMINDERS_LABEL)
            views.show(R.id.glance_count, hasTasks)
            views.show(R.id.glance_count_label, hasTasks)
            views.show(R.id.glance_overdue, hasTasks && snapshot.reminderOverdue.isNotEmpty())
            views.show(R.id.glance_flagged, hasTasks && snapshot.reminderStarred.isNotEmpty())
            views.setTextViewText(R.id.glance_overdue, snapshot.reminderOverdue)
            views.setTextViewText(R.id.glance_flagged, snapshot.reminderStarred)
            views.show(R.id.glance_message, !hasTasks)
            if (!hasTasks) {
                views.setTextViewText(R.id.glance_message, message)
            } else {
                views.setTextViewText(R.id.glance_count, snapshot.reminderCount.toString())
                views.setTextViewText(R.id.glance_count_label, KitWords.TODAY)
            }
            views.describe(R.id.glance_root, KitWords.REMINDERS_LABEL, message)
            return views
        }

        override fun wide(context: Context, snapshot: GlanceSnapshot?, now: Long): RemoteViews {
            val views = RemoteViews(context.packageName, R.layout.glance_reminders_wide)
            GlanceWidgets.openUrl(context, null, GlanceWidgets.SLOT_REMINDERS)
                ?.let { views.setOnClickPendingIntent(R.id.glance_root, it) }
            val quickAdd = snapshot?.quickAddUrl
                ?.let { GlanceWidgets.openUrl(context, it, GlanceWidgets.SLOT_ADD) }
            views.show(R.id.glance_add, quickAdd != null)
            if (quickAdd != null) {
                views.setOnClickPendingIntent(R.id.glance_add, quickAdd)
                views.setTextViewText(R.id.glance_add, "+")
                views.setContentDescription(R.id.glance_add, KitWords.REMINDERS_QUICK_ADD)
            }
            if (snapshot == null) {
                views.setTextViewText(R.id.glance_title, KitWords.REMINDERS_LABEL)
                views.setTextViewText(R.id.glance_today, "")
                views.setTextViewText(R.id.glance_message, KitWords.OPEN_DAY_PROMPT)
                views.show(R.id.glance_message, true)
                for (slot in ROWS.indices) views.show(ROWS[slot], false)
                views.describe(R.id.glance_root, KitWords.REMINDERS_LABEL, KitWords.OPEN_DAY_PROMPT)
                return views
            }
            val stale = snapshot.stale(now)
            val message = if (stale) snapshot.staleSentence else snapshot.reminderSummary
            val rows = if (stale) emptyList() else snapshot.reminders.take(ROWS.size)
            views.setTextViewText(R.id.glance_title, KitWords.REMINDERS_LABEL)
            views.setTextViewText(R.id.glance_today, if (rows.isEmpty()) "" else snapshot.reminderSummary)
            views.show(R.id.glance_message, rows.isEmpty())
            if (rows.isEmpty()) views.setTextViewText(R.id.glance_message, message)
            val said = mutableListOf(KitWords.REMINDERS_LABEL)
            for (slot in ROWS.indices) {
                val row = rows.getOrNull(slot)
                views.show(ROWS[slot], row != null)
                if (row == null) continue
                GlanceWidgets.openUrl(context, row.url, GlanceWidgets.SLOT_REMINDERS + 1 + slot)
                    ?.let { views.setOnClickPendingIntent(ROWS[slot], it) }
                views.describe(ROWS[slot], row.text, row.time)
                views.setTextViewText(TITLES[slot], row.text)
                views.setTextViewText(DUES[slot], row.time)
                views.show(DUES[slot], row.time.isNotEmpty())
                views.show(DUES_RED[slot], false)
                views.show(FLAGS[slot], false)
                said += row.text
                said += row.time
            }
            if (rows.isEmpty()) said += message
            views.describe(R.id.glance_root, *said.toTypedArray())
            return views
        }
    }
}
