package org.centraid.android.glance

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.UserManager
import android.util.AtomicFile
import android.util.SizeF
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
import org.centraid.design.KitWords
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.util.Locale
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

internal data class Slots(val owner: String, val ids: Map<Int, String>) {
    fun retained(active: String, placed: Set<Int>): Slots =
        Slots(active, if (active == owner) ids.filterKeys { it in placed } else emptyMap())

    fun assign(slot: Int, id: String): Slots? =
        copy(ids = ids + (slot to id)).takeIf { id.isNotEmpty() && it.fits }

    /** The core draws up to 32 chosen widgets, and the ready ones beside them. */
    private val fits get() = ids.values.filterNot(ReadyWidget::isReady).distinct().size <= 32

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
                .takeIf { it.fits }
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

/** What each place shows since this process drew it, so that a refresh draws only what changed. */
internal class Drawn {
    private data class Tile(val owner: String, val card: MemberWidgetCard, val sizes: List<SizeF>, val pictures: Set<String>)

    private val tiles = ConcurrentHashMap<Int, Tile>()

    fun changed(
        slot: Int, owner: String, card: MemberWidgetCard, sizes: List<SizeF>, pictures: Set<String>, draw: () -> Unit,
    ) {
        val tile = Tile(owner, card.copy(refresh_at_ms = emptyList(), from_ms = 0), sizes, pictures)
        if (tiles[slot] == tile) return
        draw()
        tiles[slot] = tile
    }

    fun forget(slot: Int) {
        tiles.remove(slot)
    }

    fun forget() = tiles.clear()
}

/** The widgets that need no choice. The core knows what each one shows by its id. */
internal enum class ReadyWidget(val provider: Class<*>, val title: String) {
    TODAY(TodayWidget::class.java, KitWords.WIDGET_TODAY),
    REMINDERS(RemindersWidget::class.java, KitWords.WIDGET_REMINDERS),
    HEALTH(HealthWidget::class.java, KitWords.WIDGET_HEALTH);

    fun size(place: SizeF?): MemberWidgetSize = when {
        this == HEALTH || place == null || place.width < 220 -> MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL
        this == TODAY && place.height > place.width * 0.75f -> MemberWidgetSize.MEMBER_WIDGET_SIZE_LARGE
        else -> MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM
    }

    fun id(place: SizeF?): String {
        val size = when (size(place)) {
            MemberWidgetSize.MEMBER_WIDGET_SIZE_LARGE -> "large"
            MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM -> "medium"
            else -> "small"
        }
        return "${name.lowercase(Locale.ROOT)}/$size"
    }

    companion object {
        fun isReady(id: String): Boolean = '/' in id
    }
}

internal object MemberWidgets {
    private val lock = Mutex()
    private val drawn = Drawn()
    private const val DUE = "org.centraid.WIDGET_DUE"
    private const val OPEN = "org.centraid.WIDGET_OPEN"
    internal const val OWNER = "widget.owner"
    internal const val RECIPE = "widget.recipe"
    internal const val TOKEN = "widget.token"
    internal const val ITEM = "widget.item"
    internal const val SLOT = AppWidgetManager.EXTRA_APPWIDGET_ID

    internal fun file(context: Context) = AtomicFile(File(context.noBackupFilesDir, "widget-slots"))
    private val sizes = mapOf(
        MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL to SmallWidget::class.java,
        MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM to MediumWidget::class.java,
        MemberWidgetSize.MEMBER_WIDGET_SIZE_LARGE to LargeWidget::class.java,
    )

    fun unlocked(context: Context) = context.getSystemService(UserManager::class.java)?.isUserUnlocked == true

    private fun slots(context: Context, provider: Class<*>): List<Int> =
        AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, provider)).toList()

    fun chosen(context: Context): Set<Int> = sizes.values.flatMap { slots(context, it) }.toSet()

    private fun ready(context: Context): Map<Int, ReadyWidget> =
        ReadyWidget.entries.flatMap { widget -> slots(context, widget.provider).map { it to widget } }.toMap()

    fun placed(context: Context): Set<Int> = chosen(context) + ready(context).keys

    private fun kept(context: Context, owner: String, slots: Set<Int>): Slots {
        val saved = Slots.read(file(context)).retained(owner, slots)
        val ready = ready(context).filterKeys { it in slots }
        return saved.copy(ids = saved.ids + ready.mapValues { (slot, widget) -> widget.id(place(context, slot)) })
    }

    private fun place(context: Context, slot: Int): SizeF? =
        sizes(AppWidgetManager.getInstance(context).getAppWidgetOptions(slot)).firstOrNull()

    /** Text size, light or dark, language and direction, and the colors of the wallpaper: a widget's words are in its picture. */
    const val LOOKS = ActivityInfo.CONFIG_FONT_SCALE or ActivityInfo.CONFIG_UI_MODE or ActivityInfo.CONFIG_LOCALE or
        ActivityInfo.CONFIG_LAYOUT_DIRECTION or ActivityInfo.CONFIG_DENSITY or Int.MIN_VALUE

    /** The system asks for the places it names, or for all of them. Our own alarm asks only for what is new by now. */
    fun asked(intent: Intent) {
        if (intent.action == DUE) return
        val slots = intent.getIntArrayExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS)
            ?: intent.getIntExtra(SLOT, 0).takeIf { it > 0 }?.let { intArrayOf(it) }
        if (slots == null) drawn.forget() else slots.forEach(drawn::forget)
    }

    fun redraw(context: Context) {
        if (placed(context).isNotEmpty()) context.sendBroadcast(Intent(context, SmallWidget::class.java))
    }

    fun sizeOf(context: Context, slot: Int): MemberWidgetSize? {
        val name = AppWidgetManager.getInstance(context).getAppWidgetInfo(slot)?.provider?.className
        return sizes.entries.firstOrNull { it.value.name == name }?.key
    }

    private fun blank(context: Context, slot: Int, ready: ReadyWidget?, ask: String): MemberWidgetCard =
        if (ready == null) MemberViews.blank(sizeOf(context, slot), ask)
        else MemberViews.blank(ready.size(place(context, slot)), KitWords.WIDGET_OPEN, ready.title)

    fun canPin(context: Context): Boolean = Build.VERSION.SDK_INT >= 26 &&
        AppWidgetManager.getInstance(context).isRequestPinAppWidgetSupported

    suspend fun pin(context: Context, effect: PinMemberWidget): Boolean {
        if (Build.VERSION.SDK_INT < 26 || !canPin(context) || effect.owner_vault_id.isEmpty() ||
            effect.owner_vault_id != AppSession.current.value?.activeVaultOwnerId || effect.id.isEmpty()
        ) return false
        val rooms = AppSession.current.value?.rooms ?: return false
        val card = effect.card ?: return false
        val provider = ComponentName(context, sizes[card.size] ?: return false)
        val pictures = widgetPictures(context, rooms, listOf(card))
        val options = android.os.Bundle()
        val wide = if (card.size.value == 1) 158f else 338f
        val heights = if (Build.VERSION.SDK_INT >= 31) List(4) { (if (card.size.value == 3) 354f else 158f) + 20 * it } else emptyList()
        val shown = MemberViews.draw(context, card, pictures, "", 0, heights.map { SizeF(wide, it) })
        options.putParcelable(AppWidgetManager.EXTRA_APPWIDGET_PREVIEW, shown)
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

    /** The vault in front is [owner]'s now, or there is none: what another vault left goes. */
    fun front(context: Context, owner: String, slots: Set<Int> = placed(context)): Slots {
        val saved = Slots.read(file(context))
        val next = kept(context, owner, slots)
        if (saved.owner != owner) clear(context, slots, if (owner.isEmpty()) KitWords.WIDGET_OPEN else KitWords.WIDGET_CHOOSE)
        if (owner.isEmpty()) file(context).delete() else if (saved != next) next.write(file(context))
        return next
    }

    suspend fun update(context: Context, session: AppSession.Open, owner: String) {
        if (!unlocked(context)) return
        withContext(Dispatchers.IO) {
            lock.withLock {
                if (session.activeVaultOwnerId != owner) return@withLock
                val slots = placed(context)
                val none = slots.isEmpty() && Slots.read(file(context)).ids.isEmpty()
                val next = front(context, owner, slots)
                if (owner.isEmpty() || none) return@withLock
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
            if (slot !in chosen(context) || session.activeVaultOwnerId != owner) return@withLock false
            val saved = kept(context, owner, slots)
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
            val saved = kept(context, owner, slots)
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
        val ready = ready(context)
        for (slot in slots.intersect(placed(context))) {
            val id = saved.ids[slot]
            val card = cards[id]
            val shown = card ?: blank(context, slot, ready[slot], if (id == null) KitWords.WIDGET_CHOOSE else KitWords.WIDGET_CHOOSE_ANOTHER)
            val sizes = sizes(manager.getAppWidgetOptions(slot))
            drawn.changed(slot, saved.owner, shown, sizes, images.keys.toSet()) {
                val tap = if (card == null) (if (slot in ready) app(context) else chooser(context, slot)) else null
                manager.updateAppWidget(slot, MemberViews.draw(context, shown, images, saved.owner, slot, sizes, tap))
            }
        }
        schedule(context, cards.values.flatMap { it.refresh_at_ms }.filter { it > System.currentTimeMillis() }.minOrNull())
    }

    /** The map or the call a button hands over to. */
    private fun hand(context: Context, url: String) {
        val address = Uri.parse(url)
        val action = if (address.scheme == "tel") Intent.ACTION_DIAL else Intent.ACTION_VIEW
        runCatching { context.startActivity(Intent(action, address).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }

    /** The sizes the launcher shows this place at, the upright one first. */
    @Suppress("DEPRECATION")
    private fun sizes(place: Bundle): List<SizeF> {
        val told = if (Build.VERSION.SDK_INT >= 31) {
            place.getParcelableArrayList<SizeF>(AppWidgetManager.OPTION_APPWIDGET_SIZES).orEmpty()
        } else {
            fun side(name: String) = place.getInt(name).toFloat()
            listOf(
                SizeF(side(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH), side(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT)),
                SizeF(side(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH), side(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT)),
            )
        }
        return told.filter { it.width >= 40 && it.height >= 40 }.distinct()
    }

    private fun app(context: Context): PendingIntent =
        PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)

    private fun chooser(context: Context, slot: Int): PendingIntent {
        val choose = Intent(context, ChooseWidgetActivity::class.java)
            .setAction(AppWidgetManager.ACTION_APPWIDGET_CONFIGURE)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra(SLOT, slot)
        return PendingIntent.getActivity(context, slot, choose, PendingIntent.FLAG_IMMUTABLE)
    }

    /** The vault did not open: no card stays on the Home Screen as if it were current. */
    fun unopened(context: Context) {
        if (unlocked(context)) clear(context, placed(context))
    }

    private fun clear(context: Context, slots: Set<Int>, ask: String = KitWords.WIDGET_OPEN) {
        val manager = AppWidgetManager.getInstance(context)
        val ready = ready(context)
        for (slot in slots) {
            drawn.forget(slot)
            val blank = blank(context, slot, ready[slot], ask)
            val sizes = sizes(manager.getAppWidgetOptions(slot))
            manager.updateAppWidget(slot, MemberViews.draw(context, blank, emptyMap(), "", slot, sizes, app(context)))
        }
        schedule(context, null)
    }

    private fun schedule(context: Context, next: Long?) {
        val manager = context.getSystemService(AlarmManager::class.java) ?: return
        val intent = Intent(context, MediumWidget::class.java).setAction(DUE)
        val alarm = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
        if (next == null) manager.cancel(alarm) else manager.set(AlarmManager.RTC, next, alarm)
    }
}
