package org.centraid.android.notify

import centraid.core.v1.NotificationAction
import centraid.core.v1.NotificationAnswered
import centraid.core.v1.NotificationCategory
import centraid.core.v1.NotificationVerb
import centraid.core.v1.PendingNotification
import centraid.core.v1.PendingPlace
import centraid.core.v1.ScheduleNotifications
import org.json.JSONArray
import org.json.JSONObject

internal object NotifyCache {
    const val VERSION: Int = 1

    fun encode(record: ScheduleNotifications): String = JSONObject()
        .put("v", VERSION)
        .put("owner_vault_id", record.owner_vault_id)
        .put("ask_permission", record.ask_permission)
        .put("channel_name", record.channel_name)
        .put("backup_channel_name", record.backup_channel_name)
        .put("live_ids", encodeStrings(record.live_ids))
        .put("cancel_delivered_ids", encodeStrings(record.cancel_delivered_ids))
        .put("all", JSONArray().apply { record.all.forEach { put(encodePending(it)) } })
        .put("categories", JSONArray().apply { record.categories.forEach { put(encodeCategory(it)) } })
        .put("completed_answers", JSONArray().apply { record.completed_answers.forEach { put(encodeAnswered(it)) } })
        .toString()

    fun decode(json: String): ScheduleNotifications? = runCatching {
        val root = JSONObject(json)
        if (root.optInt("v", 0) != VERSION) return null
        ScheduleNotifications(
            all = objects(root.optJSONArray("all")).map(::decodePending),
            categories = objects(root.optJSONArray("categories")).map(::decodeCategory),
            ask_permission = root.optBoolean("ask_permission", false),
            channel_name = root.string("channel_name"),
            live_ids = strings(root.optJSONArray("live_ids")),
            backup_channel_name = root.string("backup_channel_name"),
            completed_answers = objects(root.optJSONArray("completed_answers")).map(::decodeAnswered),
            cancel_delivered_ids = strings(root.optJSONArray("cancel_delivered_ids")),
            owner_vault_id = root.string("owner_vault_id"),
        )
    }.getOrNull()

    private fun encodePending(item: PendingNotification): JSONObject = JSONObject()
        .put("notification_id", item.notification_id)
        .put("fire_local", item.fire_local)
        .put("follows_device_zone", item.follows_device_zone)
        .put("zone", item.zone)
        .put("fire_at_ms", item.fire_at_ms)
        .put("title", item.title)
        .put("body", item.body)
        .put("category_id", item.category_id)
        .put("thread_id", item.thread_id)
        .put("immediate", item.immediate)
        .put("channel_id", item.channel_id)
        .put("source_fingerprint", item.source_fingerprint)
        .put("open_url", item.open_url)
        .put("entity_id", item.entity_id)
        .put("reminder_id", item.reminder_id)
        .put("snooze_url", item.snooze_url)
        .put("owner_vault_id", item.owner_vault_id)
        .putOpt("place", item.place?.let(::encodePlace))

    private fun decodePending(obj: JSONObject): PendingNotification = PendingNotification(
        notification_id = obj.string("notification_id"),
        fire_local = obj.string("fire_local"),
        follows_device_zone = obj.optBoolean("follows_device_zone", false),
        zone = obj.string("zone"),
        fire_at_ms = obj.optLong("fire_at_ms", 0L),
        title = obj.string("title"),
        body = obj.string("body"),
        category_id = obj.string("category_id"),
        thread_id = obj.string("thread_id"),
        immediate = obj.optBoolean("immediate", false),
        channel_id = obj.string("channel_id"),
        source_fingerprint = obj.string("source_fingerprint"),
        open_url = obj.string("open_url"),
        entity_id = obj.string("entity_id"),
        reminder_id = obj.string("reminder_id"),
        snooze_url = obj.string("snooze_url"),
        owner_vault_id = obj.string("owner_vault_id"),
        place = obj.optJSONObject("place")?.let(::decodePlace),
    )

    private fun encodePlace(place: PendingPlace): JSONObject = JSONObject()
        .put("lat", place.lat)
        .put("lon", place.lon)
        .put("radius_m", place.radius_m)
        .put("leave", place.leave)

    private fun decodePlace(obj: JSONObject): PendingPlace = PendingPlace(
        lat = obj.getDouble("lat"),
        lon = obj.getDouble("lon"),
        radius_m = obj.getDouble("radius_m"),
        leave = obj.getBoolean("leave"),
    )

    private fun encodeCategory(category: NotificationCategory): JSONObject = JSONObject()
        .put("category_id", category.category_id)
        .put(
            "actions",
            JSONArray().apply {
                category.actions.forEach { action ->
                    put(
                        JSONObject()
                            .put("verb", action.verb.value)
                            .put("label", action.label)
                            .put("snooze", action.snooze),
                    )
                }
            },
        )

    private fun decodeCategory(obj: JSONObject): NotificationCategory = NotificationCategory(
        category_id = obj.string("category_id"),
        actions = objects(obj.optJSONArray("actions")).map { action ->
            NotificationAction(
                verb = NotificationVerb.fromValue(action.optInt("verb", 0)) ?: NotificationVerb.NOTIFICATION_VERB_UNSPECIFIED,
                label = action.string("label"),
                snooze = action.string("snooze"),
            )
        },
    )

    private fun encodeAnswered(answer: NotificationAnswered): JSONObject = JSONObject()
        .put("notification_id", answer.notification_id)
        .put("verb", answer.verb.value)
        .put("press_id", answer.press_id)
        .put("owner_vault_id", answer.owner_vault_id)

    private fun decodeAnswered(obj: JSONObject): NotificationAnswered = NotificationAnswered(
        notification_id = obj.string("notification_id"),
        verb = NotificationVerb.fromValue(obj.optInt("verb", 0)) ?: NotificationVerb.NOTIFICATION_VERB_UNSPECIFIED,
        press_id = obj.string("press_id"),
        owner_vault_id = obj.string("owner_vault_id"),
    )

    private fun encodeStrings(values: List<String>): JSONArray = JSONArray().apply {
        values.forEach(::put)
    }

    private fun strings(array: JSONArray?): List<String> =
        if (array == null) emptyList() else (0 until array.length()).mapNotNull { index ->
            if (array.isNull(index)) null else array.optString(index, null)
        }

    private fun objects(array: JSONArray?): List<JSONObject> =
        if (array == null) emptyList() else (0 until array.length()).mapNotNull { array.optJSONObject(it) }

    private fun JSONObject.string(key: String): String = if (isNull(key)) "" else optString(key, "")
}
