package dev.centraid.android.glance

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.SizeF
import android.widget.RemoteViews
import dev.centraid.android.R
import dev.centraid.design.KitWords

/** A view over the selected vault's Core-owned `widget.health` snapshot. */
public class HealthWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, appWidgetIds: IntArray) = reload(context)

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, appWidgetId: Int, newOptions: Bundle) =
        reload(context)

    override fun onDeleted(context: Context, appWidgetIds: IntArray) = reload(context)

    override fun onDisabled(context: Context) = reload(context)

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == ACTION_REFRESH) reload(context) else super.onReceive(context, intent)
    }

    internal companion object {
        const val ACTION_REFRESH: String = "dev.centraid.action.HEALTH_GLANCE_REFRESH"
        private const val SLOT_OPEN = 400
        private const val WIDE_DP = 220
        private val GRID_LABELS = intArrayOf(R.id.health_label_0, R.id.health_label_1, R.id.health_label_2, R.id.health_label_3)
        private val GRID_TEXTS = intArrayOf(R.id.health_text_0, R.id.health_text_1, R.id.health_text_2, R.id.health_text_3)
        private val GRID_CELLS = intArrayOf(R.id.health_cell_0, R.id.health_cell_1, R.id.health_cell_2, R.id.health_cell_3)

        fun keep(context: Context, name: String, document: ByteArray) {
            if (name != HealthSnapshot.KEY) return
            HealthSnapshot.store(context, document.toString(Charsets.UTF_8))
            reload(context)
        }

        fun reload(context: Context) {
            val manager = AppWidgetManager.getInstance(context)
            val snapshot = HealthSnapshot.load(context)
            val now = System.currentTimeMillis()
            val ids = manager.getAppWidgetIds(ComponentName(context, HealthWidget::class.java))
            for (id in ids) {
                val small = small(context, snapshot, now)
                val wide = wide(context, snapshot, now)
                val views = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    RemoteViews(mapOf(SizeF(0f, 0f) to small, SizeF(WIDE_DP.toFloat(), 0f) to wide))
                } else {
                    val minWidth = manager.getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 0)
                    if (minWidth >= WIDE_DP) wide else small
                }
                manager.updateAppWidget(id, views)
            }
            schedule(context, ids.isNotEmpty(), snapshot, now)
        }

        private fun schedule(context: Context, placed: Boolean, snapshot: HealthSnapshot?, now: Long) {
            val alarms = context.getSystemService(Context.ALARM_SERVICE) as? AlarmManager ?: return
            val pending = PendingIntent.getBroadcast(
                context,
                SLOT_OPEN,
                Intent(ACTION_REFRESH).setClass(context, HealthWidget::class.java),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val at = snapshot?.refreshAfterMs?.takeIf { it > now }
            if (!placed || at == null) alarms.cancel(pending) else alarms.set(AlarmManager.RTC, at, pending)
        }

        private fun small(context: Context, snapshot: HealthSnapshot?, now: Long): RemoteViews {
            val views = RemoteViews(context.packageName, R.layout.glance_health_small)
            open(context, snapshot?.open)?.let { views.setOnClickPendingIntent(R.id.glance_root, it) }
            if (snapshot == null) return bare(context, views)
            val stale = snapshot.stale(now)
            val first = if (stale) null else snapshot.metrics.firstOrNull()
            val line = if (stale) "" else snapshot.lines.firstOrNull()?.text.orEmpty()
            val message = if (stale) snapshot.staleTitle.ifEmpty { snapshot.staleSentence } else snapshot.summary
            val hint = if (stale && snapshot.staleTitle.isNotEmpty()) snapshot.staleSentence else ""
            views.setTextViewText(R.id.glance_title, snapshot.title)
            views.show(R.id.health_figure, first != null)
            views.show(R.id.health_caption, false)
            views.show(R.id.health_sleep, line.isNotEmpty())
            views.show(R.id.glance_message, first == null && message.isNotEmpty())
            views.show(R.id.health_hint, hint.isNotEmpty())
            if (hint.isNotEmpty()) views.setTextViewText(R.id.health_hint, hint)
            if (first != null) {
                views.setTextViewText(R.id.health_figure, first.text)
            }
            if (line.isNotEmpty()) views.setTextViewText(R.id.health_sleep, line)
            if (first == null) views.setTextViewText(R.id.glance_message, message)
            views.describe(R.id.glance_root, snapshot.title, first?.text.orEmpty(), line, message, hint)
            return views
        }

        private fun wide(context: Context, snapshot: HealthSnapshot?, now: Long): RemoteViews {
            val views = RemoteViews(context.packageName, R.layout.glance_health_wide)
            open(context, snapshot?.open)?.let { views.setOnClickPendingIntent(R.id.glance_root, it) }
            if (snapshot == null) {
                hideCells(views, 0)
                views.show(R.id.health_hint, false)
                return bare(context, views)
            }
            val stale = snapshot.stale(now)
            val message = if (stale) snapshot.staleTitle.ifEmpty { snapshot.staleSentence } else snapshot.summary
            val hint = if (stale && snapshot.staleTitle.isNotEmpty()) snapshot.staleSentence else ""
            val metrics = if (stale) emptyList() else snapshot.metrics.take(GRID_CELLS.size)
            views.setTextViewText(R.id.glance_title, snapshot.title)
            views.show(R.id.glance_message, metrics.isEmpty() && message.isNotEmpty())
            views.show(R.id.health_hint, hint.isNotEmpty())
            if (hint.isNotEmpty()) views.setTextViewText(R.id.health_hint, hint)
            if (metrics.isEmpty()) views.setTextViewText(R.id.glance_message, message)
            val spoken = mutableListOf(snapshot.title)
            metrics.forEachIndexed { index, metric ->
                views.show(GRID_CELLS[index], true)
                views.show(GRID_LABELS[index], false)
                views.setTextViewText(GRID_TEXTS[index], metric.text)
                views.describe(GRID_CELLS[index], metric.text)
                spoken += metric.text
            }
            hideCells(views, metrics.size)
            spoken += message
            if (hint.isNotEmpty()) spoken += hint
            views.describe(R.id.glance_root, *spoken.toTypedArray())
            return views
        }

        private fun hideCells(views: RemoteViews, from: Int) {
            for (index in from until GRID_CELLS.size) views.show(GRID_CELLS[index], false)
        }

        private fun bare(context: Context, views: RemoteViews): RemoteViews {
            val title = context.applicationInfo.loadLabel(context.packageManager).toString()
            views.setTextViewText(R.id.glance_title, title)
            views.setTextViewText(R.id.glance_message, KitWords.OPEN)
            views.show(R.id.glance_message, true)
            for (id in intArrayOf(R.id.health_figure, R.id.health_caption, R.id.health_sleep, R.id.health_hint)) {
                views.show(id, false)
            }
            views.describe(
                R.id.glance_root,
                title,
                KitWords.OPEN,
            )
            return views
        }

        private fun open(context: Context, url: String?) = GlanceWidgets.openUrl(context, url, SLOT_OPEN)
    }
}
