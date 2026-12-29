package org.centraid.android.notify

import android.content.Context
import android.util.Base64
import centraid.core.v1.PendingNotification
import centraid.core.v1.ScheduleNotifications

internal class NotifyStore(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun asked(): Boolean = prefs.getBoolean(ASKED, false)

    fun markAsked() {
        prefs.edit().putBoolean(ASKED, true).commit()
    }

    fun placeAsked(): Boolean = prefs.getBoolean(PLACE_ASKED, false)

    fun markPlaceAsked() {
        prefs.edit().putBoolean(PLACE_ASKED, true).commit()
    }

    fun alwaysAsked(): Boolean = prefs.getBoolean(ALWAYS_ASKED, false)

    fun markAlwaysAsked() {
        prefs.edit().putBoolean(ALWAYS_ASKED, true).commit()
    }

    /** The places the phone was last known to be at, by the notification that watches each. */
    fun inside(notificationId: String): Boolean = notificationId in insideIds()

    fun setInside(notificationId: String, inside: Boolean) = synchronized(recordLock) {
        val held = insideIds()
        val next = if (inside) held + notificationId else held - notificationId
        if (next != held) prefs.edit().putStringSet(INSIDE, next).commit()
    }

    fun forgetInside() = synchronized(recordLock) {
        prefs.edit().remove(INSIDE).commit()
    }

    private fun insideIds(): Set<String> = prefs.getStringSet(INSIDE, emptySet()).orEmpty()

    fun activeOwner(): String = prefs.getString(ACTIVE_OWNER, "").orEmpty()

    fun setActiveOwner(ownerVaultId: String): Boolean = prefs.edit().putString(ACTIVE_OWNER, ownerVaultId).commit()

    fun load(): ScheduleNotifications = synchronized(recordLock) {
        loadRecord("")
    }

    fun load(ownerVaultId: String): ScheduleNotifications = synchronized(recordLock) {
        loadRecord(ownerVaultId)
    }

    fun loadAll(): List<ScheduleNotifications> = synchronized(recordLock) {
        val keys = prefs.all.keys.filter { it.startsWith(RECORD_PREFIX) }
        keys.mapNotNull { key -> key.removePrefix(RECORD_PREFIX).let(::decodeKey)?.let(::loadRecord) }
            .filter { it.all.isNotEmpty() || it.owner_vault_id.isNotEmpty() }
    }

    fun save(record: ScheduleNotifications): Boolean = synchronized(recordLock) {
        prefs.edit()
            .putString(recordKey(record.owner_vault_id), NotifyCache.encode(record))
            .commit()
    }

    /** Remove only the exact timed item just posted, not a newer replacement with the same id. */
    fun deliveredTimed(item: PendingNotification): Boolean = synchronized(recordLock) {
        val current = load(item.owner_vault_id)
        val kept = current.all.filterNot { !it.immediate && it == item }
        if (kept.size == current.all.size) true else save(current.copy(all = kept))
    }

    fun seenImmediates(ownerVaultId: String = ""): Set<String> =
        prefs.getStringSet(seenKey(ownerVaultId), emptySet()).orEmpty().toSet()

    fun rememberImmediates(ids: Set<String>, ownerVaultId: String = "") {
        prefs.edit().putStringSet(seenKey(ownerVaultId), ids).commit()
    }

    private fun loadRecord(ownerVaultId: String): ScheduleNotifications = runCatching {
        prefs.getString(recordKey(ownerVaultId), null)
            ?.let(NotifyCache::decode)
            ?.takeIf { it.owner_vault_id == ownerVaultId }
    }.getOrNull() ?: ScheduleNotifications(owner_vault_id = ownerVaultId)

    private fun recordKey(ownerVaultId: String): String = RECORD_PREFIX + encodeKey(ownerVaultId)
    private fun seenKey(ownerVaultId: String): String = SEEN_PREFIX + encodeKey(ownerVaultId)

    private fun encodeKey(value: String): String = Base64.encodeToString(value.toByteArray(Charsets.UTF_8), Base64.NO_WRAP)
    private fun decodeKey(value: String): String? = runCatching {
        String(Base64.decode(value, Base64.NO_WRAP), Charsets.UTF_8)
    }.getOrNull()

    private companion object {
        val recordLock: Any = Any()
        const val FILE: String = "centraid.notify"
        const val ASKED: String = "asked"
        const val PLACE_ASKED: String = "place-asked"
        const val ALWAYS_ASKED: String = "place-always-asked"
        const val INSIDE: String = "places-inside"
        const val ACTIVE_OWNER: String = "active-owner-vault"
        const val SEEN_PREFIX: String = "immediates-seen."
        const val RECORD_PREFIX: String = "record.owner."
    }
}
