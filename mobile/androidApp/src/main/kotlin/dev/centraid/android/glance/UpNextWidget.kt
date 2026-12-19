package dev.centraid.android.glance

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.widget.RemoteViews
import dev.centraid.android.R
import dev.centraid.design.KitWords

public class UpNextWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, appWidgetIds: IntArray) =
        GlanceWidgets.reload(context)

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, appWidgetId: Int, newOptions: Bundle) =
        GlanceWidgets.reload(context)

    override fun onDeleted(context: Context, appWidgetIds: IntArray) = GlanceWidgets.reschedule(context)

    override fun onDisabled(context: Context) = GlanceWidgets.reschedule(context)

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == GlanceWidgets.ACTION_REFRESH) GlanceWidgets.reload(context) else super.onReceive(context, intent)
    }

    internal object Draw : GlanceWidgets.Renderer {
        private val TIMES = intArrayOf(R.id.glance_row_time_0, R.id.glance_row_time_1, R.id.glance_row_time_2, R.id.glance_row_time_3)
        private val TIMES_RED = intArrayOf(R.id.glance_row_time_red_0, R.id.glance_row_time_red_1, R.id.glance_row_time_red_2, R.id.glance_row_time_red_3)
        private val TITLES = intArrayOf(R.id.glance_row_title_0, R.id.glance_row_title_1, R.id.glance_row_title_2, R.id.glance_row_title_3)
        private val ROWS = intArrayOf(R.id.glance_row_0, R.id.glance_row_1, R.id.glance_row_2, R.id.glance_row_3)
        private val DAYS = intArrayOf(R.id.glance_day_0, R.id.glance_day_1, R.id.glance_day_2, R.id.glance_day_3)

        override fun small(context: Context, snapshot: GlanceSnapshot?, now: Long): RemoteViews {
            val views = RemoteViews(context.packageName, R.layout.glance_up_next_small)
            val first = snapshot?.next(now)
            GlanceWidgets.openUrl(context, first?.url, GlanceWidgets.SLOT_UP_NEXT)
                ?.let { views.setOnClickPendingIntent(R.id.glance_root, it) }
            if (snapshot == null) return bare(views, small = true)
            val stale = snapshot.stale(now)
            val message = if (stale) snapshot.staleSentence else snapshot.nothingElse
            views.setTextViewText(R.id.glance_title, snapshot.title)
            views.show(R.id.glance_time, !first?.time.isNullOrEmpty())
            views.show(R.id.glance_time_red, false)
            views.show(R.id.glance_item, first != null)
            views.show(R.id.glance_message, first == null)
            views.show(R.id.glance_place, !first?.place.isNullOrEmpty())
            if (first != null) {
                views.setTextViewText(R.id.glance_time, first.time)
                views.setTextViewText(R.id.glance_item, first.text)
                views.setTextViewText(R.id.glance_place, first.place)
            } else {
                views.setTextViewText(R.id.glance_message, message)
            }
            views.describe(R.id.glance_root, snapshot.title, first?.time.orEmpty(), first?.text ?: message, first?.place.orEmpty())
            return views
        }

        override fun wide(context: Context, snapshot: GlanceSnapshot?, now: Long): RemoteViews {
            val views = RemoteViews(context.packageName, R.layout.glance_up_next_wide)
            GlanceWidgets.openUrl(context, null, GlanceWidgets.SLOT_UP_NEXT)
                ?.let { views.setOnClickPendingIntent(R.id.glance_root, it) }
            if (snapshot == null) {
                hideRows(views, 0)
                return bare(views, small = false)
            }
            views.setTextViewText(R.id.glance_title, snapshot.title)
            val stale = snapshot.stale(now)
            val message = if (stale) snapshot.staleSentence else snapshot.nothingElse
            val today = snapshot.upcoming(now).take(ROWS.size)
            val rows = if (stale) emptyList() else today + snapshot.tomorrow.take(ROWS.size - today.size)
            views.show(R.id.glance_message, today.isEmpty())
            val said = mutableListOf(snapshot.title)
            if (today.isEmpty()) {
                views.setTextViewText(R.id.glance_message, message)
                said += message
            }
            rows.forEachIndexed { slot, row ->
                views.show(DAYS[slot], slot == today.size)
                if (slot == today.size) {
                    views.setTextViewText(DAYS[slot], snapshot.tomorrowLabel)
                    said += snapshot.tomorrowLabel
                }
                views.show(ROWS[slot], true)
                GlanceWidgets.openUrl(context, row.url, GlanceWidgets.SLOT_UP_NEXT + 1 + slot)
                    ?.let { views.setOnClickPendingIntent(ROWS[slot], it) }
                views.describe(ROWS[slot], row.time, row.text)
                views.setTextViewText(TIMES[slot], row.time)
                views.show(TIMES[slot], row.time.isNotEmpty())
                views.show(TIMES_RED[slot], false)
                views.setTextViewText(TITLES[slot], row.text)
                said += row.time
                said += row.text
            }
            hideRows(views, rows.size)
            views.describe(R.id.glance_root, *said.toTypedArray())
            return views
        }

        private fun hideRows(views: RemoteViews, from: Int) {
            for (slot in from until ROWS.size) {
                views.show(DAYS[slot], false)
                views.show(ROWS[slot], false)
            }
        }

        private fun bare(views: RemoteViews, small: Boolean): RemoteViews {
            views.setTextViewText(R.id.glance_title, KitWords.TODAY)
            views.setTextViewText(R.id.glance_message, KitWords.OPEN_DAY_PROMPT)
            views.show(R.id.glance_message, true)
            if (small) {
                views.show(R.id.glance_time, false)
                views.show(R.id.glance_time_red, false)
                views.show(R.id.glance_item, false)
                views.show(R.id.glance_place, false)
            }
            views.describe(R.id.glance_root, KitWords.TODAY, KitWords.OPEN_DAY_PROMPT)
            return views
        }
    }
}
