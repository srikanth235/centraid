package dev.centraid.android.glance

import android.content.Context
import android.util.AtomicFile
import java.io.File
import java.io.IOException
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/** Health's active-vault `widget.health` device snapshot, copied through DeviceGet by AppSession. */
internal data class HealthMetric(
    val metric: String,
    val value: String,
    val unit: String,
    val label: String,
) {
    val text: String get() = label.ifBlank { listOf(value, unit).filter(String::isNotBlank).joinToString(" ") }
}

internal data class HealthLine(val text: String, val url: String, val kind: String)

internal data class HealthSnapshot(
    val title: String,
    val day: String,
    val summary: String,
    val refreshAfterMs: Long,
    val staleTitle: String,
    val staleSentence: String,
    val open: String,
    val metrics: List<HealthMetric>,
    val lines: List<HealthLine>,
) {
    fun stale(nowMs: Long): Boolean = refreshAfterMs > 0L && nowMs >= refreshAfterMs

    companion object {
        const val VERSION = 1
        const val KEY = "widget.health"

        fun load(context: Context): HealthSnapshot? {
            val text = try {
                AtomicFile(file(context)).openRead().use { it.readBytes().toString(Charsets.UTF_8) }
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

        internal fun parse(text: String): HealthSnapshot? = try {
            val root = JSONObject(text)
            if (root.optInt("v", 0) != VERSION) return null
            HealthSnapshot(
                title = root.optString("title"),
                day = root.optString("day"),
                summary = root.optString("summary"),
                refreshAfterMs = root.optLong("refresh_after_ms", 0L),
                staleTitle = root.optString("stale_title"),
                staleSentence = root.optString("stale_sentence"),
                open = root.optString("open"),
                metrics = objects(root.optJSONArray("metrics")).map { item ->
                    HealthMetric(
                        metric = item.optString("metric"),
                        value = item.optString("value"),
                        unit = item.optString("unit"),
                        label = item.optString("label"),
                    )
                },
                lines = objects(root.optJSONArray("lines")).map { item ->
                    HealthLine(item.optString("text"), item.optString("url"), item.optString("kind"))
                },
            )
        } catch (_: JSONException) {
            null
        }

        private fun objects(array: JSONArray?): List<JSONObject> =
            if (array == null) emptyList() else (0 until array.length()).mapNotNull { array.optJSONObject(it) }
    }
}
