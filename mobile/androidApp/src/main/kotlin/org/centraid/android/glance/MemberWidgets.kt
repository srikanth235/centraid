package org.centraid.android.glance

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.UserManager
import android.util.AtomicFile
import android.util.SizeF
import android.widget.RemoteViews
import centraid.core.v1.MemberWidgetCard
import centraid.core.v1.MemberWidgetPlacements
import centraid.core.v1.MemberWidgetRequest
import centraid.core.v1.MemberWidgetSize
import centraid.core.v1.MemberWidgetSnapshot
import centraid.core.v1.MemberWidgetTap
import centraid.core.v1.PinMemberWidget
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.centraid.android.MainActivity
import org.centraid.android.session.AppSession
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.util.UUID

internal data class Slots(val owner: String, val ids: Map<Int, String>) {
    fun retained(active: String, placed: Set<Int>): Slots =
        Slots(active, if (active == owner) ids.filterKeys { it in placed } else emptyMap())

    fun assign(slot: Int, id: String): Slots? =
        copy(ids = ids + (slot to id)).takeIf { id.isNotEmpty() && it.ids.values.distinct().size <= 32 }

    fun accepts(slot: Int, active: String, id: String): Boolean =
        owner.isNotEmpty() && owner == active && ids[slot] == id

    fun placements() = MemberWidgetPlacements(ids = ids.values.distinct().sorted())

    fun write(file: AtomicFile) {
        val mapping = JSONObject()
        ids.forEach { (slot, value) -> mapping.put(slot.toString(), value) }
        val data = JSONObject().put("owner", owner).put("slots", mapping).toString()
        val out = file.startWrite()
        try {
            out.write(data.toByteArray())
            file.finishWrite(out)
        } catch (e: IOException) {
            file.failWrite(out)
            throw e
        }
    }

    companion object {
        fun read(file: AtomicFile): Slots = runCatching {
            val data = JSONObject(file.readFully().decodeToString())
            val slots = data.getJSONObject("slots")
            Slots(data.getString("owner"), slots.keys().asSequence().associate { it.toInt() to slots.getString(it) })
                .takeIf { it.ids.values.distinct().size <= 32 }
        }.getOrNull() ?: Slots("", emptyMap())
    }
}

internal fun MemberWidgetCard.allows(token: String, navigation: Boolean): Boolean {
    if (token.isEmpty()) return false
    if (navigation && (open_token == token || rows.any { it.open_token == token })) return true
    return (rows.mapNotNull { it.button } + listOfNotNull(button)).any {
        it.opens_app == navigation && it.token == token
    }
}

internal object MemberWidgets {
    private val lock = Mutex()
    private const val OPEN = "org.centraid.WIDGET_OPEN"
    internal const val OWNER = "widget.owner"
    internal const val RECIPE = "widget.recipe"
    internal const val TOKEN = "widget.token"
    internal const val ITEM = "widget.item"
    internal const val SLOT = AppWidgetManager.EXTRA_APPWIDGET_ID

    private fun file(context: Context) = AtomicFile(File(context.noBackupFilesDir, "widget-slots"))
    private val sizes = mapOf(
        MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL to SmallWidget::class.java,
        MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM to MediumWidget::class.java,
        MemberWidgetSize.MEMBER_WIDGET_SIZE_LARGE to LargeWidget::class.java,
    )

    fun unlocked(context: Context) = context.getSystemService(UserManager::class.java)?.isUserUnlocked == true

    fun placed(context: Context): Set<Int> {
        val manager = AppWidgetManager.getInstance(context)
        return sizes.values.flatMap { manager.getAppWidgetIds(ComponentName(context, it)).toList() }.toSet()
    }

    fun sizeOf(context: Context, slot: Int): MemberWidgetSize? {
        val name = AppWidgetManager.getInstance(context).getAppWidgetInfo(slot)?.provider?.className
        return sizes.entries.firstOrNull { it.value.name == name }?.key
    }

    fun canPin(context: Context): Boolean = Build.VERSION.SDK_INT >= 26 &&
        AppWidgetManager.getInstance(context).isRequestPinAppWidgetSupported

    fun pin(context: Context, effect: PinMemberWidget): Boolean {
        if (Build.VERSION.SDK_INT < 26 || !canPin(context) || effect.owner_vault_id.isEmpty() ||
            effect.owner_vault_id != AppSession.current.value?.activeVaultOwnerId || effect.id.isEmpty()
        ) return false
        val rooms = AppSession.current.value?.rooms ?: return false
        val draft = rooms.tabs.value[rooms.activeTab.value]?.room?.ready?.blocks?.firstNotNullOfOrNull { it.widget_preview }
        val options = android.os.Bundle()
        if (draft != null && draft.size == effect.size) {
            options.putParcelable(AppWidgetManager.EXTRA_APPWIDGET_PREVIEW, MemberViews.draw(context, draft, emptyMap(), "", 0))
        }
        val provider = ComponentName(context, sizes[effect.size] ?: return false)
        val intent = Intent(context, ConfirmWidget::class.java)
            .setAction(UUID.randomUUID().toString())
            .putExtra(OWNER, effect.owner_vault_id).putExtra(RECIPE, effect.id)
        val flags = PendingIntent.FLAG_ONE_SHOT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
        val callback = PendingIntent.getBroadcast(context, 0, intent, flags)
        return runCatching {
            AppWidgetManager.getInstance(context).requestPinAppWidget(provider, options, callback)
        }.getOrDefault(false)
    }

    fun link(context: Context, slot: Int, owner: String, id: String, token: String, item: String, nav: Boolean): PendingIntent? {
        if (token.isEmpty() || slot <= 0) return null
        val base = if (nav) navigation(context) else Intent(context, WidgetButton::class.java)
        val intent = base.putExtra(SLOT, slot).putExtra(OWNER, owner).putExtra(RECIPE, id)
            .putExtra(TOKEN, token).putExtra(ITEM, item)
        intent.addCategory(UUID.nameUUIDFromBytes("$owner/$id/$token".toByteArray()).toString())
        return if (nav) PendingIntent.getActivity(context, slot, intent, PendingIntent.FLAG_IMMUTABLE)
        else PendingIntent.getBroadcast(context, slot, intent, PendingIntent.FLAG_IMMUTABLE)
    }

    private fun navigation(context: Context) = Intent(context, MainActivity::class.java)
        .setAction(OPEN)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)

    fun fallback(context: Context, source: Intent) {
        val intent = navigation(context).putExtra(SLOT, source.getIntExtra(SLOT, 0))
            .putExtra(OWNER, source.getStringExtra(OWNER)).putExtra(RECIPE, source.getStringExtra(RECIPE))
            .putExtra(TOKEN, source.getStringExtra(ITEM))
        runCatching { context.startActivity(intent) }
    }

    fun arrived(context: Context, intent: Intent) {
        if (intent.action != OPEN) return
        val session = AppSession.current.value ?: return
        intent.action = null
        val app = context.applicationContext
        session.scope.launch { withTimeoutOrNull(8000L) { deliver(app, session, intent, true) } }
    }

    suspend fun update(context: Context, session: AppSession.Open, owner: String) {
        if (!unlocked(context)) return
        withContext(Dispatchers.IO) {
            lock.withLock {
                val slots = placed(context)
                val saved = Slots.read(file(context))
                if (slots.isEmpty() && saved.ids.isEmpty()) return@withLock
                if (session.activeVaultOwnerId != owner) return@withLock
                if (owner.isEmpty()) {
                    clear(context, slots)
                    return@withLock
                }
                val next = saved.retained(owner, slots)
                if (saved != next) {
                    clear(context, slots)
                    next.write(file(context))
                }
                val result = session.core.widgetRequest(MemberWidgetRequest(owner_vault_id = owner, replace = next.placements()))
                if (session.activeVaultOwnerId != owner) return@withLock
                if (result?.snapshot == null) clear(context, slots)
                else publish(context, session, slots, next, result.snapshot!!)
            }
        }
    }

    suspend fun bind(context: Context, session: AppSession.Open, owner: String, slot: Int, recipe: String): Boolean {
        if (owner.isEmpty() || session.notificationOwner.awaitOwner() != owner) return false
        return lock.withLock {
            val slots = placed(context)
            if (slot !in slots || session.activeVaultOwnerId != owner) return@withLock false
            val saved = Slots.read(file(context)).retained(owner, slots)
            val next = saved.assign(slot, recipe) ?: return@withLock false
            val result = session.core.widgetRequest(MemberWidgetRequest(owner_vault_id = owner, replace = next.placements()))
            val snapshot = result?.snapshot ?: return@withLock false
            if (session.activeVaultOwnerId != owner || snapshot.owner_vault_id != owner ||
                snapshot.cards.none { it.id == recipe } || slot !in placed(context)
            ) return@withLock false
            next.write(file(context))
            publish(context, session, slots, next, snapshot)
            true
        }
    }

    suspend fun deliver(context: Context, session: AppSession.Open, intent: Intent, nav: Boolean): Boolean {
        val owner = intent.getStringExtra(OWNER) ?: return false
        val slot = intent.getIntExtra(SLOT, 0)
        val id = intent.getStringExtra(RECIPE) ?: return false
        val token = intent.getStringExtra(TOKEN) ?: return false
        if (!unlocked(context) || session.notificationOwner.awaitOwner() != owner) return false
        val answer = lock.withLock {
            val slots = placed(context)
            val saved = Slots.read(file(context)).retained(owner, slots)
            if (!saved.accepts(slot, session.activeVaultOwnerId, id) || saved.owner != owner) return false
            val request = MemberWidgetRequest(owner_vault_id = owner)
            val fresh = session.core.widgetRequest(request.copy(replace = saved.placements()))?.snapshot ?: return false
            if (fresh.owner_vault_id != owner || session.activeVaultOwnerId != owner) return false
            if (fresh.cards.none { it.id == id && it.allows(token, nav) }) {
                publish(context, session, slots, saved, fresh)
                return true
            }
            val result = session.core.widgetRequest(request.copy(tap = MemberWidgetTap(id, token)))
            val snapshot = result?.snapshot ?: return false
            if (owner != session.activeVaultOwnerId || owner != snapshot.owner_vault_id) return false
            publish(context, session, slots, saved, snapshot)
            result
        }
        if (session.activeVaultOwnerId != owner) return false
        if (answer.message.isNotEmpty()) session.rooms.tell(answer.message)
        if (nav && answer.open_room.isNotEmpty()) session.rooms.open(answer.open_room)
        if (nav && answer.open_url.isNotEmpty()) hand(context, answer.open_url)
        return listOf(answer.open_room, answer.open_url, answer.message).any(String::isNotEmpty) || answer.committed
    }

    private suspend fun publish(
        context: Context, session: AppSession.Open, slots: Set<Int>, saved: Slots, snapshot: MemberWidgetSnapshot,
    ) {
        if (snapshot.owner_vault_id != saved.owner) return clear(context, slots)
        val cards = snapshot.cards.associateBy { it.id }
        val images = widgetPictures(context, session.rooms, cards.values)
        val manager = AppWidgetManager.getInstance(context)
        if (session.activeVaultOwnerId != saved.owner || !unlocked(context)) return clear(context, slots)
        for (slot in slots.intersect(placed(context))) {
            val id = saved.ids[slot]
            val card = cards[id]
            val views = if (card == null) MemberViews.empty(context, slot, id != null)
            else sized(context, manager.getAppWidgetOptions(slot), card, images, saved.owner, slot)
            manager.updateAppWidget(slot, views)
        }
        schedule(context, cards.values.flatMap { it.refresh_at_ms }.filter { it > System.currentTimeMillis() }.minOrNull())
    }

    /** The map or the call a button hands over to. */
    private fun hand(context: Context, url: String) {
        val address = Uri.parse(url)
        val action = if (address.scheme == "tel") Intent.ACTION_DIAL else Intent.ACTION_VIEW
        runCatching { context.startActivity(Intent(action, address).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }

    /** The card at the size its place has, once for each way up the phone is held. */
    private fun sized(
        context: Context, place: Bundle, card: MemberWidgetCard, images: Map<String, Bitmap>, owner: String, slot: Int,
    ): RemoteViews {
        fun side(name: String) = place.getInt(name).toFloat()
        val upright = SizeF(side(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH), side(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT))
        val across = SizeF(side(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH), side(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT))
        val sides = listOf(upright, across).filter { it.width >= 40 && it.height >= 40 }.distinct()
        fun draw(size: SizeF) = MemberViews.draw(context, card, images, owner, slot, size.width, size.height, sides.size)
        return when {
            sides.isEmpty() -> MemberViews.draw(context, card, images, owner, slot)
            sides.size == 1 -> draw(sides[0])
            Build.VERSION.SDK_INT >= 31 -> RemoteViews(sides.associateWith(::draw))
            else -> RemoteViews(draw(across), draw(upright))
        }
    }

    private fun clear(context: Context, slots: Set<Int>) {
        if (slots.isNotEmpty()) {
            val views = MemberViews.empty(context, 0, false)
            views.setOnClickPendingIntent(
                org.centraid.android.R.id.member_placeholder,
                PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE),
            )
            AppWidgetManager.getInstance(context).updateAppWidget(slots.toIntArray(), views)
        }
        schedule(context, null)
    }

    private fun schedule(context: Context, next: Long?) {
        val manager = context.getSystemService(AlarmManager::class.java) ?: return
        val intent = Intent(context, MediumWidget::class.java)
        val alarm = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
        if (next == null) manager.cancel(alarm) else manager.set(AlarmManager.RTC, next, alarm)
    }
}
