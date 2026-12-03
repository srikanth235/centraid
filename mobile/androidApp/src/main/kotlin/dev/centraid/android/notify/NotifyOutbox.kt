package dev.centraid.android.notify

import android.content.Context
import android.content.SharedPreferences
import centraid.core.v1.NotificationAnswered
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject

internal class NotifyOutbox(private val prefs: SharedPreferences) {
    constructor(context: Context) : this(context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE))

    data class Press(
        val pressId: String,
        val notificationId: String,
        val verb: Int,
        val entityId: String = "",
        val dateId: String = "",
        val fieldId: String = "",
        val atMs: Long = 0L,
        val ownerVaultId: String = "",
    )

    @Synchronized
    fun add(
        notificationId: String,
        verb: Int,
        pressId: String = UUID.randomUUID().toString(),
        entityId: String = "",
        dateId: String = "",
        fieldId: String = "",
        atMs: Long = System.currentTimeMillis(),
        ownerVaultId: String = "",
        nowMs: Long = atMs,
    ): Press? {
        val press = Press(pressId, notificationId, verb, entityId, dateId, fieldId, atMs, ownerVaultId)
        val existing = bounded(read(), nowMs).filterNot { it.pressId == pressId }
        val next = bounded(existing + press, nowMs)
        return if (next.any { it.pressId == pressId } && write(next)) press else null
    }

    @Synchronized
    fun remove(pressId: String, nowMs: Long = System.currentTimeMillis()) {
        val stored = read()
        val next = bounded(stored.filterNot { it.pressId == pressId }, nowMs)
        if (next != stored) write(next)
    }

    @Synchronized
    fun acknowledge(answer: NotificationAnswered, nowMs: Long = System.currentTimeMillis()) {
        val stored = read()
        val press = stored.firstOrNull { it.pressId == answer.press_id } ?: return
        if (press.notificationId == answer.notification_id &&
            press.verb == answer.verb.value &&
            press.ownerVaultId == answer.owner_vault_id
        ) {
            val next = bounded(stored.filterNot { it.pressId == press.pressId }, nowMs)
            write(next)
        }
    }

    @Synchronized
    fun pending(nowMs: Long = System.currentTimeMillis()): List<Press> {
        val stored = read()
        val items = bounded(stored, nowMs)
        if (items != stored) write(items)
        return items
    }

    private fun read(): List<Press> {
        val raw = prefs.getString(ITEMS, null) ?: return emptyList()
        return decode(raw)
    }

    private fun write(items: List<Press>): Boolean =
        prefs.edit().putString(ITEMS, encode(items)).commit()

    private fun bounded(items: List<Press>, nowMs: Long): List<Press> {
        val fresh = items.filter { press ->
            press.atMs > 0L && (press.atMs >= nowMs || nowMs - press.atMs <= RETENTION_MS)
        }
        if (fresh.size <= MAX_PENDING) return fresh
        return fresh
            .sortedWith(compareBy<Press> { it.atMs }.thenBy { it.pressId })
            .takeLast(MAX_PENDING)
    }

    private fun encode(items: List<Press>): String = JSONObject()
        .put("v", VERSION)
        .put(
            "items",
            JSONArray().apply {
                items.forEach { press ->
                    put(
                        JSONObject()
                            .put("press_id", press.pressId)
                            .put("notification_id", press.notificationId)
                            .put("verb", press.verb)
                            .put("entity_id", press.entityId)
                            .put("date_id", press.dateId)
                            .put("field_id", press.fieldId)
                            .put("at_ms", press.atMs)
                            .put("owner_vault_id", press.ownerVaultId),
                    )
                }
            },
        )
        .toString()

    private fun decode(raw: String): List<Press> = runCatching {
        val root = JSONObject(raw)
        if (root.optInt("v", 0) != VERSION) return emptyList()
        val array = root.optJSONArray("items") ?: return emptyList()
        (0 until array.length()).mapNotNull { index ->
            val obj = array.optJSONObject(index) ?: return@mapNotNull null
            val pressId = obj.string("press_id")
            if (pressId.isEmpty() || !obj.has("verb")) return@mapNotNull null
            val verb = runCatching { obj.getInt("verb") }.getOrNull() ?: return@mapNotNull null
            Press(
                pressId = pressId,
                notificationId = obj.string("notification_id"),
                verb = verb,
                entityId = obj.string("entity_id"),
                dateId = obj.string("date_id"),
                fieldId = obj.string("field_id"),
                atMs = obj.optLong("at_ms", 0L),
                ownerVaultId = obj.getString("owner_vault_id"),
            )
        }
    }.getOrDefault(emptyList())

    private fun JSONObject.string(key: String): String = if (isNull(key)) "" else optString(key, "")

    internal companion object {
        const val VERSION: Int = 1
        const val MAX_PENDING: Int = 256
        const val RETENTION_MS: Long = 30L * 24L * 60L * 60L * 1000L
        const val ITEMS: String = "outbox"
        private const val FILE: String = "centraid.notify.outbox"
    }
}
