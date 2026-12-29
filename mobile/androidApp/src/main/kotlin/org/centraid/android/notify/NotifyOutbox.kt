package org.centraid.android.notify

import android.content.Context
import android.content.SharedPreferences
import centraid.core.v1.NotificationAnswered
import org.centraid.android.kit.effectAttempt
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
        val reminderId: String = "",
        val snooze: String = "",
        val atMs: Long = 0L,
        val ownerVaultId: String = "",
    )

    fun add(
        notificationId: String,
        verb: Int,
        pressId: String = UUID.randomUUID().toString(),
        entityId: String = "",
        reminderId: String = "",
        snooze: String = "",
        atMs: Long = System.currentTimeMillis(),
        ownerVaultId: String = "",
        nowMs: Long = atMs,
    ): Press? = synchronized(recordLock) {
        if (pressId.isBlank()) return null
        val press = Press(pressId, notificationId, verb, entityId, reminderId, snooze, atMs, ownerVaultId)
        val existing = bounded(read() ?: return null, nowMs).filterNot { it.pressId == pressId }
        val next = bounded(existing + press, nowMs)
        if (next.any { it.pressId == pressId } && write(next)) press else null
    }

    fun remove(pressId: String, nowMs: Long = System.currentTimeMillis()): Unit = synchronized(recordLock) {
        val stored = read() ?: return
        val next = bounded(stored.filterNot { it.pressId == pressId }, nowMs)
        if (next != stored) write(next)
    }

    fun acknowledge(answer: NotificationAnswered, nowMs: Long = System.currentTimeMillis()): Unit = synchronized(recordLock) {
        val stored = read() ?: return
        val press = stored.firstOrNull { it.pressId == answer.press_id } ?: return
        if (press.notificationId == answer.notification_id &&
            press.verb == answer.verb.value &&
            press.ownerVaultId == answer.owner_vault_id
        ) {
            val next = bounded(stored.filterNot { it.pressId == press.pressId }, nowMs)
            write(next)
        }
    }

    fun pending(nowMs: Long = System.currentTimeMillis()): List<Press> = synchronized(recordLock) {
        val stored = read() ?: return emptyList()
        val items = bounded(stored, nowMs)
        if (items != stored) write(items)
        items
    }

    private fun write(items: List<Press>): Boolean = effectAttempt {
        prefs.edit().putString(ITEMS, encode(items)).commit()
    }.getOrDefault(false)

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
                            .put("reminder_id", press.reminderId)
                            .put("snooze", press.snooze)
                            .put("at_ms", press.atMs)
                            .put("owner_vault_id", press.ownerVaultId),
                    )
                }
            },
        )
        .toString()

    // A missing outbox is empty. An unreadable one must survive the next mutation intact.
    private fun read(): List<Press>? = effectAttempt {
        val raw = prefs.getString(ITEMS, null) ?: return emptyList()
        val root = JSONObject(raw)
        if (root.get("v") != VERSION) return null
        val array = root.getJSONArray("items")
        List(array.length()) { index ->
            val obj = array.getJSONObject(index)
            val pressId = obj.get("press_id") as String
            val atMs = when (val time = obj.get("at_ms")) {
                is Long -> time
                is Int -> time.toLong()
                else -> return null
            }
            if (pressId.isBlank() || atMs <= 0L) return null
            Press(
                pressId = pressId,
                notificationId = obj.get("notification_id") as String,
                verb = obj.get("verb") as Int,
                entityId = obj.get("entity_id") as String,
                reminderId = obj.get("reminder_id") as String,
                snooze = obj.get("snooze") as String,
                atMs = atMs,
                ownerVaultId = obj.get("owner_vault_id") as String,
            )
        }
    }.getOrNull()

    internal companion object {
        const val VERSION: Int = 1
        const val MAX_PENDING: Int = 256
        const val RETENTION_MS: Long = 30L * 24L * 60L * 60L * 1000L
        const val ITEMS: String = "outbox"
        private val recordLock = Any()
        private const val FILE: String = "centraid.notify.outbox"
    }
}
