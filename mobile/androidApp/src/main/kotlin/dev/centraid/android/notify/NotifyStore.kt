package dev.centraid.android.notify

import android.content.Context
import android.util.Base64
import centraid.core.v1.ScheduleNotifications
import centraid.core.v1.PendingNotification

/**
 * WHAT THIS PHONE HAS PUT IN THE OS, AND WHETHER IT ASKED (#1173).
 *
 * The record is the last `ScheduleNotifications` that was performed, as its own proto bytes: the
 * items (every field), the categories (their buttons and words) and the channel's name. It is what a
 * diff runs against, what the alarm receiver reads to word a notification, and what a reboot re-arms
 * from. A dedicated preferences file, kept out of every backup: `android:allowBackup="false"` and both
 * rule files exclude the `sharedpref` domain (see the manifest), so it never moves to another phone.
 */
internal class NotifyStore(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** Whether the permission prompt was ever shown by this app for notifications. */
    fun asked(): Boolean = prefs.getBoolean(ASKED, false)

    fun markAsked() {
        prefs.edit().putBoolean(ASKED, true).commit()
    }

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
        val records = keys.mapNotNull { key -> key.removePrefix(RECORD_PREFIX).let(::decodeKey)?.let(::loadRecord) }
        val hasUnboundRecord = prefs.contains(recordKey(""))
        val legacy = if (prefs.contains(RECORD) && !hasUnboundRecord) listOf(loadRecord("")) else emptyList()
        (legacy + records).filter { it.all.isNotEmpty() || it.owner_vault_id.isNotEmpty() }
    }

    fun save(record: ScheduleNotifications): Boolean = synchronized(recordLock) {
        val owner = record.owner_vault_id
        prefs.edit()
            .putInt(VERSION, NotifyCache.VERSION)
            .putString(recordKey(owner), Base64.encodeToString(ScheduleNotifications.ADAPTER.encode(record), Base64.NO_WRAP))
            .commit()
    }

    /** Remove only the exact timed item just posted, not a newer replacement with the same id. */
    fun deliveredTimed(item: PendingNotification): Boolean = synchronized(recordLock) {
        val current = load(item.owner_vault_id)
        val kept = current.all.filterNot { !it.immediate && it == item }
        if (kept.size == current.all.size) true else save(current.copy(all = kept))
    }

    fun seenImmediates(ownerVaultId: String = ""): Set<String> =
        (prefs.getStringSet(seenKey(ownerVaultId), null)
            ?: if (ownerVaultId.isEmpty()) prefs.getStringSet(LEGACY_SEEN, emptySet()) else emptySet())
            .orEmpty().toSet()

    fun rememberImmediates(ids: Set<String>, ownerVaultId: String = "") {
        prefs.edit().putStringSet(seenKey(ownerVaultId), ids).commit()
    }

    private fun loadRecord(ownerVaultId: String): ScheduleNotifications = runCatching {
        val saved = prefs.getString(recordKey(ownerVaultId), null)?.let {
            NotifyCache.decode(Base64.decode(it, Base64.NO_WRAP), prefs.getInt(VERSION, 0))
        } ?: if (ownerVaultId.isEmpty()) {
            prefs.getString(RECORD, null)?.let { NotifyCache.decode(Base64.decode(it, Base64.NO_WRAP), prefs.getInt(VERSION, 0)) }
        } else null
        saved?.takeIf { it.owner_vault_id == ownerVaultId }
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
        const val ACTIVE_OWNER: String = "active-owner-vault"
        const val VERSION: String = "record-version"
        const val SEEN_PREFIX: String = "immediates-seen."
        const val LEGACY_SEEN: String = "immediates-seen"
        const val RECORD: String = "record"
        const val RECORD_PREFIX: String = "record.owner."
    }
}
