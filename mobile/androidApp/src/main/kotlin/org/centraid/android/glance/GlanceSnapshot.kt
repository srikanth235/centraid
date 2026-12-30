package org.centraid.android.glance

import android.content.Context
import android.net.Uri
import android.util.AtomicFile
import org.centraid.design.KitWords
import java.io.File
import java.io.IOException
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

private fun JSONObject.optionalText(key: String): String = (opt(key) as? String).orEmpty()

internal data class GlanceLine(
    val text: String,
    val url: String,
    val kind: String,
    val time: String,
    val allDay: Boolean,
    val atMs: Long?,
    val place: String = "",
)

internal data class GlanceSnapshot(
    val title: String,
    val day: String,
    val summary: String,
    val refreshAfterMs: Long,
    val staleSentence: String,
    val quickAddUrl: String?,
    val lines: List<GlanceLine>,
    val tomorrow: List<GlanceLine>,
    val tomorrowLabel: String,
    val nothingElse: String,
    val reminders: List<GlanceLine>,
    val reminderSummary: String,
    val reminderCount: Int,
    val reminderOverdue: String,
    val reminderStarred: String,
) {
    fun stale(nowMs: Long): Boolean = refreshAfterMs > 0L && nowMs >= refreshAfterMs

    fun upcoming(nowMs: Long): List<GlanceLine> =
        if (stale(nowMs)) emptyList() else lines.filter { it.allDay || it.atMs == null || it.atMs > nowMs }

    fun next(nowMs: Long): GlanceLine? {
        val ahead = upcoming(nowMs)
        return ahead.firstOrNull { !it.allDay } ?: ahead.firstOrNull()
    }

    fun nextRefresh(nowMs: Long): Long? {
        if (stale(nowMs)) return null
        val deadline = refreshAfterMs.takeIf { it > nowMs }
        return lines.asSequence().filterNot { it.allDay }.mapNotNull { it.atMs }
            .filter { it > nowMs && (deadline == null || it < deadline) }
            .minOrNull() ?: deadline
    }

    companion object {
        const val VERSION: Int = 1
        const val KEY: String = "widget.today"

        fun load(context: Context): GlanceSnapshot? {
            val existing = file(context).takeIf(File::isFile) ?: return null
            val text = try {
                AtomicFile(existing).openRead().use { it.readBytes().toString(Charsets.UTF_8) }
            } catch (_: IOException) {
                return null
            }
            return parse(text)
        }

        internal fun file(context: Context): File = File(context.filesDir, KEY)

        fun store(context: Context, value: String?) {
            val target = file(context)
            if (value == null) {
                AtomicFile(target).delete()
                return
            }
            val atomic = AtomicFile(target)
            val output = atomic.startWrite()
            try {
                output.write(value.toByteArray(Charsets.UTF_8))
                atomic.finishWrite(output)
            } catch (error: IOException) {
                atomic.failWrite(output)
                throw error
            }
        }

        internal fun parse(text: String): GlanceSnapshot? = try {
            val root = JSONObject(text)
            if (root.optInt("v", 0) != VERSION) {
                null
            } else {
                GlanceSnapshot(
                    title = root.optString("title"),
                    day = root.optString("day"),
                    summary = root.optString("summary"),
                    refreshAfterMs = root.optLong("refresh_after_ms", 0L),
                    staleSentence = root.optString("stale_sentence"),
                    quickAddUrl = quickAdd(root),
                    lines = lines(root.optJSONArray("lines")),
                    tomorrow = lines(root.optJSONArray("tomorrow")),
                    tomorrowLabel = root.optString("tomorrow_label"),
                    nothingElse = root.optString("nothing_else", root.optString("summary")),
                    reminders = lines(root.optJSONArray("reminders")),
                    reminderSummary = root.optString("reminder_summary", KitWords.OPEN_DAY_PROMPT),
                    reminderCount = root.optInt("reminder_count"),
                    reminderOverdue = root.optionalText("reminder_overdue"),
                    reminderStarred = root.optionalText("reminder_starred"),
                )
            }
        } catch (_: JSONException) {
            null
        }

        private fun quickAdd(root: JSONObject): String? {
            val owner = root.optString("owner_vault_id").takeIf { it.isNotBlank() } ?: return null
            val value = root.optString("quick_add_url")
            val uri = Uri.parse(value)
            return value.takeIf {
                uri.scheme == "centraid" && uri.host == "open" &&
                    uri.pathSegments == listOf("task", "new") &&
                    uri.getQueryParameters("owner_vault_id") == listOf(owner)
            }
        }

        private fun lines(array: JSONArray?): List<GlanceLine> {
            if (array == null) return emptyList()
            return (0 until array.length()).mapNotNull { index ->
                val row = array.optJSONObject(index) ?: return@mapNotNull null
                GlanceLine(
                    text = row.optString("text"),
                    url = row.optString("url"),
                    kind = row.optString("kind"),
                    time = row.optString("time"),
                    allDay = row.optBoolean("all_day"),
                    atMs = if (row.isNull("at_ms")) null else row.optLong("at_ms"),
                    place = row.optionalText("place"),
                )
            }
        }
    }
}
