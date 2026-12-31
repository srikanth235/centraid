package org.centraid.android.glance

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Rect
import android.graphics.drawable.BitmapDrawable
import android.util.AtomicFile
import android.util.DisplayMetrics
import android.util.SizeF
import android.view.View
import android.view.ViewGroup
import android.widget.Chronometer
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.TextView
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.view.children
import centraid.core.v1.MemberWidgetBar
import centraid.core.v1.MemberWidgetButton
import centraid.core.v1.MemberWidgetCard
import centraid.core.v1.MemberWidgetDose
import centraid.core.v1.MemberWidgetDots
import centraid.core.v1.MemberWidgetDrawing
import centraid.core.v1.MemberWidgetPicture
import centraid.core.v1.MemberWidgetRibbon
import centraid.core.v1.MemberWidgetRow
import centraid.core.v1.MemberWidgetSize
import centraid.core.v1.MemberWidgetSpan
import org.centraid.android.R
import org.centraid.android.session.AppSession
import org.centraid.design.KitWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File
import java.util.Locale
import kotlin.math.roundToInt

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class MemberWidgetTest {
    private val context: Context get() = RuntimeEnvironment.getApplication()
    private val card = MemberWidgetCard(
        id = "a",
        size = MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM,
        drawing = MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_LIST,
        label = "Today",
        answer = "2",
        spoken = "Two reminders",
        open_token = "card",
        button = MemberWidgetButton(token = "open", opens_app = true),
        rows = listOf(
            MemberWidgetRow(
                text = "Reminder",
                detail = "17:00",
                spoken = "Reminder due today",
                open_token = "item",
                button = MemberWidgetButton(text = "Done", spoken = "Complete reminder", token = "done"),
            ),
        ),
    )

    @Test
    fun repeatedCopiesAreOnePlacementAndNeverMigrateAcrossOwners() {
        val both = Slots("a", mapOf(1 to "x", 2 to "x", 3 to "y"))
        val file = AtomicFile(File(context.noBackupFilesDir, "test-slots"))
        both.write(file)
        assertEquals(both, Slots.read(file))
        assertEquals(listOf("x", "y"), both.placements().ids)
        assertEquals(listOf("x"), both.retained("a", setOf(2)).placements().ids)
        assertTrue(both.retained("a", emptySet()).ids.isEmpty())
        assertTrue(both.retained("b", setOf(1, 2, 3)).ids.isEmpty())
        assertFalse(both.accepts(1, "b", "x"))
        assertFalse(both.accepts(3, "a", "x"))
        assertFalse(both.accepts(4, "a", "y"))
        val full = Slots("a", (1..32).associateWith { it.toString() })
        assertNull(full.assign(33, "new"))
        assertEquals(32, full.assign(33, "1")?.placements()?.ids?.size)
        assertEquals(33, full.assign(33, ReadyWidget.HEALTH.id(null))?.placements()?.ids?.size)
    }

    @Test
    fun openingAnotherVaultOrNoneLeavesNothingOfTheFirst() {
        val manager = AppWidgetManager.getInstance(context)
        val file = MemberWidgets.file(context)
        fun place(slot: Int, kind: Class<*>) = shadowOf(manager).addBoundWidget(
            slot, AppWidgetProviderInfo().apply { provider = ComponentName(context, kind) },
        )
        for ((index, owner) in listOf("a", "b", "", null).withIndex()) {
            val chosen = index * 10
            val ready = ReadyWidget.entries.associateBy { chosen + 1 + it.ordinal }
            place(chosen, SmallWidget::class.java)
            for ((slot, widget) in ready) place(slot, widget.provider)
            val slots = ready.keys + chosen
            val first = MemberWidgets.front(context, "a", slots).assign(chosen, "x")!!
            assertEquals("today/small", first.ids[chosen + 1])
            assertEquals(ready.size + 1, first.ids.size)
            first.write(file)
            val shown = card.copy(size = MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL)
            for (slot in slots) manager.updateAppWidget(slot, MemberViews.draw(context, shown, emptyMap(), "a", slot))
            fun spoken(slot: Int) = all(shadowOf(manager).getViewFor(slot)).mapNotNull { it.contentDescription?.toString() }
            for (slot in slots) assertTrue(spoken(slot).containsAll(listOf(card.spoken, card.rows[0].button!!.spoken)))
            if (owner == null) MemberWidgets.unopened(context) else MemberWidgets.front(context, owner, slots)
            for (slot in slots) {
                if (owner == "a") {
                    assertTrue(card.spoken in spoken(slot))
                    continue
                }
                val ask = if (owner == "b" && slot == chosen) KitWords.WIDGET_CHOOSE else KitWords.WIDGET_OPEN
                assertEquals(listOf("${ready[slot]?.title ?: KitWords.WIDGET_MEMBER}. $ask"), spoken(slot))
            }
            val kept = when (owner) {
                "" -> Slots("", emptyMap())
                "b" -> Slots("b", first.ids - chosen)
                else -> first
            }
            assertEquals(kept, Slots.read(file))
            assertEquals(owner != "", file.baseFile.exists())
        }
    }

    @Test
    fun aReadyWidgetShowsWhatFillsItsPlaceBest() {
        val places = listOf(null, SizeF(180f, 200f), SizeF(340f, 200f), SizeF(340f, 460f), SizeF(270f, 300f))
        fun ids(widget: ReadyWidget) = places.map { widget.id(it).substringAfter("/") }
        assertEquals(listOf("small", "small", "medium", "large", "large"), ids(ReadyWidget.TODAY))
        assertEquals(listOf("small", "small", "medium", "medium", "medium"), ids(ReadyWidget.REMINDERS))
        assertEquals(List(places.size) { "small" }, ids(ReadyWidget.HEALTH))
        assertEquals("reminders/medium", ReadyWidget.REMINDERS.id(places[2]))
    }

    @Test
    fun theLauncherAddsAReminderOnlyWhileItsVaultIsOpen() {
        fun link() = ShortcutManagerCompat.getDynamicShortcuts(context).singleOrNull()?.intent?.dataString
        QuickAddShortcut.refresh(context, "vault/one")
        assertEquals("centraid://open/task/new?owner_vault_id=vault%2Fone", link())
        QuickAddShortcut.refresh(context, "two")
        assertEquals("centraid://open/task/new?owner_vault_id=two", link())
        AppSession.vaultUnread(context)
        assertNull(link())
        QuickAddShortcut.refresh(context, "two")
        QuickAddShortcut.refresh(context, "")
        assertNull(link())
    }

    @Test
    fun aRefreshDrawsOnlyThePlacesThatChanged() {
        val drawn = Drawn()
        val sizes = listOf(SizeF(158f, 158f))
        val done = mutableListOf<Int>()
        fun refresh(first: MemberWidgetCard, second: MemberWidgetCard = card, at: List<SizeF> = sizes): List<Int> {
            done.clear()
            for ((slot, shown) in listOf(1 to first, 2 to second)) {
                drawn.changed(slot, "a", shown, at, emptySet()) { done += slot }
            }
            return done.toList()
        }
        assertEquals(listOf(1, 2), refresh(card))
        assertEquals(emptyList<Int>(), refresh(card.copy(from_ms = 5, refresh_at_ms = listOf(9))))
        assertEquals(listOf(1), refresh(card.copy(answer = "1")))
        assertEquals(listOf(1, 2), refresh(card.copy(answer = "1"), at = listOf(SizeF(338f, 158f))))
        drawn.forget(2)
        assertEquals(listOf(1, 2), refresh(card, at = listOf(SizeF(338f, 158f))))
        drawn.forget()
        assertEquals(listOf(1, 2), refresh(card, at = listOf(SizeF(338f, 158f))))
    }

    @Test
    fun anOpenIntentCannotBeTurnedIntoAWrite() {
        for (open in listOf("card", "item", "open")) {
            assertTrue(card.allows(open, navigation = true))
            assertFalse(card.allows(open, navigation = false))
        }
        assertFalse(card.allows("done", navigation = true))
        assertTrue(card.allows("done", navigation = false))
        for (unknown in listOf("", "former")) {
            assertFalse(card.allows(unknown, navigation = true))
            assertFalse(card.allows(unknown, navigation = false))
        }
    }

    @Test
    fun aReplacementButtonNeverOverwritesTheGestureAlreadyInFlight() {
        fun button(token: String): PendingIntent =
            requireNotNull(MemberWidgets.link(context, 2, "owner", "x", token, "item", false))
        val first = button("first")
        val next = button("next")
        assertTrue(first.isImmutable)
        assertFalse(button("FB") == button("Ea"))
        assertTrue(first.isBroadcast)
        assertEquals("first", shadowOf(first).savedIntent.getStringExtra(MemberWidgets.TOKEN))
        assertEquals("next", shadowOf(next).savedIntent.getStringExtra(MemberWidgets.TOKEN))
        assertNull(MemberWidgets.link(context, 0, "", "", "next", "", false))
    }

    @Test
    fun previewAndPlacedWidgetsAreDrawnTheSameAndOnlyThePlacedOneIsTouched() {
        assertTrue(picture(shown(card, slot = 0)).sameAs(picture(shown(card, slot = 17))))
        for (slot in listOf(0, 17)) {
            val view = shown(card, slot = slot)
            val tick = touch(view, "Complete reminder")
            assertEquals(slot > 0, tick.isClickable)
            assertEquals("Reminder due today", touch(view, "Reminder due today").contentDescription)
            assertEquals("Two reminders", view.findViewById<View>(android.R.id.background).contentDescription)
        }
    }

    @Test
    fun changingTheContentsOfAReusedSlotRemovesThePhotoAndTheOldControls() {
        val photo = MemberWidgetCard(
            id = "a", size = MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL, open_token = "photo", spoken = "Lisbon",
            drawing = MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PHOTO, label = "Lisbon", picture = MemberWidgetPicture(photo_id = "p"),
        )
        val bitmap = Bitmap.createBitmap(20, 20, Bitmap.Config.ARGB_8888)
        val first = MemberViews.draw(context, photo, mapOf("p" to bitmap), "owner", 3)
        val view = first.apply(context, FrameLayout(context))
        val lisbon = picture(view)
        assertTrue(touches(view).isEmpty())
        MemberViews.draw(context, card, emptyMap(), "owner", 3).reapply(context, view)
        assertFalse(lisbon.sameAs(picture(view)))
        assertTrue(touch(view, "Complete reminder").isClickable)
        first.reapply(context, view)
        assertTrue(lisbon.sameAs(picture(view)))
        assertTrue(touches(view).isEmpty())
    }

    @Test
    fun rightToLeftKeepsTheTickAtTheStartAndTheTimeAtTheEnd() {
        for (direction in listOf("en", "ar")) {
            val mirrored = context.with { setLayoutDirection(Locale(direction)) }
            val view = shown(card, mirrored)
            val tick = place(view, touch(view, "Complete reminder"))
            val untimed = card.copy(rows = card.rows.map { it.copy(detail = "") })
            val time = changed(picture(view), picture(shown(untimed, mirrored)))
            assertEquals(direction == "ar", tick.left > time.left)
        }
    }

    @Test
    fun everyDrawingKeepsItsTouchAreasOnTheTileAndWideEnough() {
        for (large in listOf(1f, 1.3f, 2f)) {
            val grown = context.with { fontScale = large }
            for (drawing in drawings()) {
                val view = shown(drawing, grown)
                val tile = Rect(0, 0, view.width, view.height)
                assertTrue(touches(view).all { tile.contains(place(view, it)) })
                val finger = 48 * grown.resources.displayMetrics.density - 1
                for (touch in touches(view)) {
                    val action = drawing.button?.spoken == touch.contentDescription || touch.contentDescription == "Complete"
                    if (action) assertTrue("${drawing.drawing} at $large: ${touch.width} by ${touch.height}", touch.width >= finger)
                }
            }
        }
    }

    @Test
    fun aSmallListShowsTwoRowsWhenATitleIsTooLongForOneLine() {
        val row = card.rows[0].copy(button = null)
        fun rows(titles: List<String>): Int {
            val rows = titles.mapIndexed { index, title -> row.copy(text = title, spoken = title, open_token = "$index") }
            val list = card.copy(size = MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL, rows = rows)
            return all(shown(list)).count { it.contentDescription?.toString() in titles }
        }
        val long = "Return the library books"
        assertEquals(3, rows(listOf("Oat milk", "Light bulbs", "Spinach")))
        assertEquals(2, rows(listOf(long, "Oat milk", "Spinach")))
        assertEquals(2, rows(listOf("Oat milk", long, "Spinach")))
        assertEquals(2, rows(listOf("Oat milk", "Spinach", long)))
        assertEquals(1, rows(listOf(long)))
    }

    @Test
    fun theTimeLeftIsCountedDownByThePhone() {
        val soon = System.currentTimeMillis() + 25 * 60_000
        val next = MemberWidgetCard(
            id = "n", size = MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL, drawing = MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_NEXT,
            label = "Next", answer = "In ", answer_until_ms = soon, note = "Dentist",
        )
        val clock = all(shown(next)).filterIsInstance<Chronometer>().single()
        assertTrue(clock.isCountDown)
        assertEquals("In %s", clock.format)
        assertEquals(1, all(shown(next)).filterIsInstance<TextView>().size)
        val past = all(shown(next.copy(answer_until_ms = 1, answer = "Now")))
        assertTrue(past.none { it is Chronometer })
    }

    @Test
    fun aLauncherNeverRefusesThePicturesOfALargeWidget() {
        val phone = DisplayMetrics().apply { density = 2.625f; widthPixels = 1080; heightPixels = 2424 }
        val large = listOf(SizeF(366f, 460f), SizeF(780f, 210f))
        val folding = large + listOf(SizeF(420f, 420f), SizeF(600f, 380f))
        fun pixels(sizes: List<SizeF>, copies: Int): Float {
            val side = phone.density * MemberViews.sharpness(sizes, copies, phone)
            return copies * sizes.map { it.width * side * it.height * side }.sum()
        }
        assertEquals(1f, MemberViews.sharpness(large, 1, phone))
        for (sizes in listOf(large.take(1), large, folding)) {
            for (copies in 1..2) assertTrue(pixels(sizes, copies) < 1.5f * phone.widthPixels * phone.heightPixels)
        }
    }

    private fun drawings(): List<MemberWidgetCard> {
        val action = MemberWidgetButton(text = "Add a glass", spoken = "Add a glass of water", icon = "Plus", token = "act")
        val row = MemberWidgetRow(
            text = "Renew the passport before Lisbon", detail = "17:00", icon = "Pin", spoken = "Renew", open_token = "row",
            button = MemberWidgetButton(text = "Done", spoken = "Complete", icon = "Check", token = "done"),
        )
        val base = MemberWidgetCard(
            id = "a", label = "Goa", answer = "18 days", note = "Friday 16 January", open_token = "card", spoken = "Goa in 18 days",
            picture = MemberWidgetPicture(initials = "RK"), percent = 52, dots = MemberWidgetDots(lit = 18, total = 36),
            bars = (1..7).map { MemberWidgetBar(value_ = it * 12, label = "M", now = it == 7) },
            doses = (1..4).map { MemberWidgetDose(label = "08:00") }, button = action, rows = List(3) { row }, heading = "Before Goa",
            ribbon = MemberWidgetRibbon(events = listOf(MemberWidgetSpan(100, 200)), now = 300, hours = listOf("8", "12", "16", "20")),
        )
        val small = listOf(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13).mapNotNull(MemberWidgetDrawing::fromValue)
        val wide = listOf(2, 3, 5, 9, 11, 12, 15).mapNotNull(MemberWidgetDrawing::fromValue)
        return small.map { base.copy(drawing = it, size = MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL) } +
            wide.map { base.copy(drawing = it, size = MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM) } +
            base.copy(drawing = MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_DAY, size = MemberWidgetSize.MEMBER_WIDGET_SIZE_LARGE)
    }

    private fun shown(card: MemberWidgetCard, on: Context = context, slot: Int = 3): View {
        val density = on.resources.displayMetrics.density
        val wide = if (card.size.value == 1) 158 else 338
        val high = if (card.size.value == 3) 354 else 158
        val view = MemberViews.draw(on, card, emptyMap(), "owner", slot).apply(on, FrameLayout(on))
        view.layoutDirection = on.resources.configuration.layoutDirection
        fun exactly(side: Int) = View.MeasureSpec.makeMeasureSpec((side * density).roundToInt(), View.MeasureSpec.EXACTLY)
        view.measure(exactly(wide), exactly(high))
        view.layout(0, 0, view.measuredWidth, view.measuredHeight)
        return view
    }

    private fun Context.with(change: Configuration.() -> Unit): Context =
        createConfigurationContext(Configuration(resources.configuration).apply(change))

    private fun all(view: View): List<View> =
        listOf(view) + ((view as? ViewGroup)?.children?.flatMap { all(it) }?.toList() ?: emptyList())

    private fun picture(view: View): Bitmap =
        (view.findViewById<ImageView>(R.id.member_picture).drawable as BitmapDrawable).bitmap

    /** The part of the tile that two pictures do not share. */
    private fun changed(a: Bitmap, b: Bitmap): Rect {
        val part = Rect()
        for (x in 0 until a.width) for (y in 0 until a.height) if (a.getPixel(x, y) != b.getPixel(x, y)) part.union(x, y, x + 1, y + 1)
        return part
    }

    private fun touches(view: View) = all(view).filter { it.id == R.id.member_touch }

    private fun touch(view: View, spoken: String) = touches(view).first { it.contentDescription == spoken }

    private fun place(root: View, view: View): Rect {
        val place = Rect(0, 0, view.width, view.height)
        (root as ViewGroup).offsetDescendantRectToMyCoords(view, place)
        return place
    }
}
