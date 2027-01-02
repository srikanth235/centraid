package org.centraid.android.room

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarItem
import centraid.core.v1.RoomCalendarItemKind
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomCategoryGrid
import centraid.core.v1.RoomCategoryTile
import centraid.core.v1.RoomChatBanner
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatPhase
import centraid.core.v1.RoomChatSetup
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomHealthMetric
import centraid.core.v1.RoomHealthMetrics
import centraid.core.v1.RoomInitials
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoShelf
import centraid.core.v1.RoomPhotoShelves
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSwipe
import centraid.core.v1.RoomThumb
import centraid.core.v1.RoomWidget
import centraid.core.v1.RoomWidgetChecklist
import centraid.core.v1.RoomWidgetRow
import centraid.core.v1.RoomWidgetSize
import centraid.core.v1.RoomWidgetState
import centraid.core.v1.RoomWidgets
import org.centraid.android.kit.HeaderAddKey
import org.centraid.android.kit.HeaderKey
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitPillButton
import org.centraid.android.kit.KitSwitch
import org.centraid.android.kit.BandKey
import org.centraid.android.kit.Surface
import org.centraid.android.kit.UndoPill
import org.centraid.android.kit.appAccent
import org.centraid.android.room.chat.ChatBannerCard
import org.centraid.android.room.chat.ChatButtons
import org.centraid.android.room.chat.ChatChangeCard
import org.centraid.android.room.chat.ChatGlyphKey
import org.centraid.android.room.chat.ChatPill
import org.centraid.android.room.chat.ChatSetupCard
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomCardPressTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private lateinit var view: View
    private lateinit var frame: Bitmap

    private fun inBothThemes(content: @Composable () -> Unit, check: () -> Unit) {
        val dark = mutableStateOf(false)
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = dark.value) {
                Column(Modifier.fillMaxSize().background(Surface.page)) { content() }
            }
        }
        frame = rule.runOnIdle { Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888) }
        try {
            for (night in listOf(false, true)) {
                rule.runOnIdle { dark.value = night }
                rule.waitForIdle()
                rule.mainClock.autoAdvance = false
                check()
                rule.mainClock.autoAdvance = true
            }
        } finally {
            rule.mainClock.autoAdvance = true
            frame.recycle()
        }
    }

    private fun sample(bounds: Rect): Map<String, List<Int>> = rule.runOnIdle {
        view.draw(Canvas(frame))
        // Sample small areas so an unchanged glyph pixel cannot hide the tint behind it.
        fun pixels(x: Int, y: Int, radius: Int = 2): List<Int> {
            val size = radius * 2 + 1
            val colors = IntArray(size * size)
            frame.getPixels(colors, 0, size, x - radius, y - radius, size, size)
            return colors.toList()
        }
        val left = bounds.left.toInt()
        val top = bounds.top.toInt()
        val x = bounds.center.x.toInt()
        val y = bounds.center.y.toInt()
        mapOf(
            "leading edge" to pixels(left + 4, y),
            "mark" to pixels(left + 44, y, 6),
            "middle" to pixels(x, y, 6),
            "trailing edge" to pixels(bounds.right.toInt() - 4, y),
            "top edge" to pixels(x, top + 4),
            "bottom edge" to pixels(x, bounds.bottom.toInt() - 4),
            "corner" to pixels(left + 1, top + 1, 0),
        )
    }

    private fun quickTaps(id: String, tag: String = id, rounded: Boolean = true, unmerged: Boolean = false) {
        val node = rule.onNodeWithTag(tag, useUnmergedTree = unmerged).assertIsDisplayed()
        val bounds = node.fetchSemanticsNode().boundsInRoot
        val idle = sample(bounds)
        for (position in listOf("start", "center", "end")) {
            node.performTouchInput {
                val edge = 4.dp.toPx()
                val x = when (position) {
                    "start" -> edge
                    "end" -> width - edge
                    else -> centerX
                }
                click(Offset(x, centerY))
            }
            rule.mainClock.advanceTimeByFrame()
            val pressed = sample(bounds)
            val label = "$id from $position"
            for ((region, before) in idle) {
                if (region == "corner") {
                    if (rounded) assertEquals("$label, outside rounded corner", before, pressed[region])
                } else {
                    assertNotEquals("$label, $region", before, pressed[region])
                }
            }
            rule.mainClock.advanceTimeBy(200)
            assertEquals("$label, release", idle, sample(bounds))
            assertEquals("$label, dispatched action", listOf(id), taps)
            taps.clear()
        }
    }

    @Test
    fun homeReminderTitlesWrapInBothThemes() = checkHomeReminder(1f)

    @Test
    fun largerHomeReminderTextLeavesRoomForTheNameAndCount() = checkHomeReminder(1.5f)

    private fun checkHomeReminder(scale: Float) {
        val title = "Pay electricity bill and confirm the revised payment date"
        val card = RoomWidget(
            widget_key = "reminders", app_key = "reminders", name = "Reminders",
            selector_id = "tile/reminders", glyph = RoomGlyph(icon = "Check"),
            count_label = "12 today", state = RoomWidgetState.ROOM_WIDGET_STATE_CONTENT,
            size = RoomWidgetSize.ROOM_WIDGET_SIZE_MEDIUM, tall = true,
            checklist = RoomWidgetChecklist(titles = listOf(title, "Renew passport")),
        )
        val widgets = RoomWidgets(
            rows = listOf(RoomWidgetRow(widget_keys = listOf(card.widget_key))),
            widgets = listOf(card),
        )
        inBothThemes(
            content = {
                CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, scale)) {
                    RoomWidgetsBlock(widgets, taps::add)
                }
            },
            check = {
                for (text in listOf(card.name, card.count_label, title, "Renew passport")) {
                    val layouts = mutableListOf<TextLayoutResult>()
                    val node = rule.onNodeWithText(text, useUnmergedTree = true).assertIsDisplayed()
                    node.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!(layouts)
                    val layout = layouts.single()
                    assertEquals(text, false, layout.didOverflowHeight)
                    assertEquals(text, false, layout.multiParagraph.didExceedMaxLines)
                    assertEquals(text, text.length, layout.getLineEnd(layout.lineCount - 1, visibleEnd = true))
                    for (line in 0 until layout.lineCount) {
                        assertEquals(text, false, layout.isLineEllipsized(line))
                        assertEquals(text, true, layout.getLineLeft(line) >= 0f)
                        assertEquals(text, true, layout.getLineRight(line) <= layout.size.width)
                    }
                }
            },
        )
    }

    @Test
    fun everyHomeWidgetTintsToBothEdgesOnTheFirstFrame() {
        val rows = listOf(
            listOf("calendar", "reminders"), listOf("photos"),
            listOf("money", "health", "people"), listOf("locker", "notes", "docs"),
        )
        val widgets = RoomWidgets(
            rows = rows.map { RoomWidgetRow(widget_keys = it) },
            widgets = rows.flatMap { row ->
                row.map { app ->
                    RoomWidget(
                        widget_key = app, app_key = app, name = app.replaceFirstChar { it.uppercase() },
                        selector_id = "home/$app", state = RoomWidgetState.ROOM_WIDGET_STATE_EMPTY,
                        invite = "Open", size = when (row.size) {
                            1 -> RoomWidgetSize.ROOM_WIDGET_SIZE_LARGE
                            2 -> RoomWidgetSize.ROOM_WIDGET_SIZE_MEDIUM
                            else -> RoomWidgetSize.ROOM_WIDGET_SIZE_SMALL
                        },
                    )
                }
            },
        )
        inBothThemes(
            content = { RoomWidgetsBlock(widgets, taps::add) },
            check = { widgets.widgets.forEach { quickTaps(it.selector_id) } },
        )
    }

    @Test
    fun scrollingRowsIncludeSettingsIconsPeopleInitialsAndSwipeableContent() {
        fun mark(icon: String) = RoomMark(glyph = RoomGlyph(icon = icon, hue_key = "graphite"))
        val trash = RoomSwipe(selector_id = "trash", label = "Move to trash", icon = "Trash")
        val rows = listOf(
            RoomRow(selector_id = "settings/apps", title = "Connected apps", mark = mark("Smartphone"), chevron = true),
            RoomRow(selector_id = "locker/login", title = "Example", mark = mark("Lock"), chevron = true),
            RoomRow(selector_id = "people/contact", title = "Ari Lee", mark = RoomMark(initials = RoomInitials(text = "AL", round = true))),
            RoomRow(selector_id = "notes/entry", title = "Journal", snippet = "Sunday walk", swipe = trash),
            RoomRow(selector_id = "money/tx", title = "Market", trailing = "₹100", swipe = trash),
            RoomRow(selector_id = "reminders/inbox", title = "Inbox", trailing = "2", mark = mark("Inbox")),
        )
        inBothThemes(
            content = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    rows.forEach { row ->
                        GroupedRow(true, true, Modifier.testTag("card/${row.selector_id}")) {
                            RoomRowBlock(row, taps::add, hairline = false)
                        }
                    }
                }
            },
            check = { rows.forEach { quickTaps(it.selector_id, "card/${it.selector_id}") } },
        )
    }

    @Test
    fun documentCardsAnnounceSelectionOnTheClickableItemOnlyWhilePicking() {
        val picking = mutableStateOf(false)
        val picked = mutableStateOf("doc/one")
        val ids = listOf("doc/one", "doc/two")
        rule.setContent {
            CentraidTheme {
                val cards = ids.map { id ->
                    RoomDocCard(
                        selector_id = id,
                        title = "Guide",
                        a11y_label = "Guide, Today",
                        picking = picking.value,
                        selected = picked.value == id,
                    )
                }
                RoomDocCardsBlock(RoomDocCards(cards = cards), onTap = { picked.value = it })
            }
        }
        val first = rule.onNodeWithTag(ids.first())
        val second = rule.onNodeWithTag(ids.last())
        val noSelection = SemanticsMatcher.keyNotDefined(SemanticsProperties.Selected)
        first.assert(noSelection).assertContentDescriptionEquals("Guide, Today")
        rule.runOnIdle { picking.value = true }
        first.assertIsSelected()
        second.assertIsNotSelected().performClick()
        first.assertIsNotSelected()
        second.assertIsSelected().assertContentDescriptionEquals("Guide, Today")
        rule.runOnIdle { picking.value = false }
        second.assert(noSelection)
    }

    @Test
    fun documentCardsPhotoShelvesHealthMetricsAndReminderTilesShowQuickTaps() {
        val docs = RoomDocCards(cards = listOf(RoomDocCard(selector_id = "doc", title = "Guide", badge = "PDF")))
        val shelves = RoomPhotoShelves(shelves = listOf(RoomPhotoShelf(selector_id = "album", title = "Weekend")))
        val metrics = RoomHealthMetrics(metrics = listOf(
            RoomHealthMetric(selector_id = "steps", label = "Steps", value_ = "500", wide = true),
            RoomHealthMetric(selector_id = "weight", label = "Weight", value_ = "70", unit = "kg"),
        ))
        val today = RoomCategoryTile(selector_id = "today", label = "Today", count_label = "2", glyph = RoomGlyph(icon = "Calendar"))
        inBothThemes(
            content = {
                RoomDocCardsBlock(docs, taps::add)
                RoomPhotoShelvesBlock(shelves, taps::add)
                RoomHealthMetricsBlock(metrics, taps::add)
                RoomCategoryGridBlock(RoomCategoryGrid(tiles = listOf(today)), taps::add)
            },
            check = {
                quickTaps("doc")
                quickTaps("album", rounded = false)
                quickTaps("steps")
                quickTaps("weight")
                quickTaps("today")
            },
        )
    }

    @Test
    fun openFactsIncludeTheLabelAndGuttersButKeepRevealAndCopyIndependent() {
        val fact = RoomFact(
            label = "Account", value_ = "Example", sealed_ = true,
            open_selector_id = "open", reveal_selector_id = "reveal", copy_selector_id = "copy",
        )
        inBothThemes(
            content = { RoomFactsBlock(RoomFacts(inline_ = true, facts = listOf(fact)), taps::add) },
            check = {
                quickTaps("open", tag = "block-facts")
                rule.onNodeWithText("Account", useUnmergedTree = true).performTouchInput { click() }
                rule.onNodeWithTag("reveal").performTouchInput { click() }
                rule.onNodeWithTag("copy").performTouchInput { click() }
                rule.mainClock.advanceTimeBy(200)
                assertEquals(listOf("open", "reveal", "copy"), taps)
                taps.clear()
            },
        )
    }

    @Test
    fun filledButtonsShowFeedbackOverTheirOwnBackgrounds() {
        inBothThemes(
            content = {
                InkButton(label = "Continue", testTag = "continue") { taps += "continue" }
                Box(Modifier.testTag("allow-bounds")) {
                    KitPillButton(label = "Allow", onPress = { taps += "allow" })
                }
                HeaderAddKey(iconKey = "Plus", label = "Add", testTag = "add") { taps += "add" }
            },
            check = {
                quickTaps("continue")
                quickTaps("allow", tag = "allow-bounds")
                quickTaps("add")
            },
        )
    }

    @Test
    fun saveActiveFilterAndChatPrimaryKeysTintTheirFillInBothThemes() {
        fun action(label: String) = RoomAction(label = label, selector_id = label, enabled = true)
        val save = RoomExplicitSave(save_enabled = true, save_selector_id = "save", save_label = "Save")
        val setup = RoomChatSetup(phase = RoomChatPhase.ROOM_CHAT_PHASE_OFFER, title = "Chat", actions = listOf(action("Download")))
        inBothThemes(
            content = {
                RoomSheetHeader("Event", save, "", taps::add)
                HeaderKey("Sliders", "Filter", "filter", active = true) { taps += "filter" }
                ChatSetupCard(setup, taps::add)
                ChatBannerCard(RoomChatBanner(title = "Chat", action = action("Update")), taps::add)
                ChatButtons(listOf(action("Eating out").copy(primary = true)), taps::add)
                ChatChangeCard(RoomChatChange(confirm = action("Confirm")), taps::add)
                val ink = appAccent("")
                ChatGlyphKey("ArrowUp", "Send", "send", ink.onFill, fill = ink.fill) { taps += "send" }
                ChatGlyphKey("ArrowUp", "Send", "disabled", Surface.meta, enabled = false, fill = Surface.border) { taps += "disabled" }
            },
            check = {
                for (id in listOf("save", "filter", "Download", "Update", "Eating out", "Confirm", "send", "disabled")) {
                    val node = rule.onNodeWithTag(id).assertIsDisplayed()
                    val bounds = node.fetchSemanticsNode().boundsInRoot
                    val inset = with(rule.density) { if (id == "send" || id == "filter") 14.dp.toPx() else 11.dp.toPx() }
                    fun fill() = rule.runOnIdle {
                        view.draw(Canvas(frame))
                        frame.getPixel(bounds.center.x.toInt(), (bounds.center.y - inset).toInt())
                    }
                    val idle = fill()
                    node.performTouchInput { click() }
                    rule.mainClock.advanceTimeByFrame()
                    if (id == "disabled") {
                        node.assertIsNotEnabled()
                        assertEquals(id, idle, fill())
                        assertEquals(id, emptyList<String>(), taps)
                    } else {
                        val changeInRed = kotlin.math.abs(android.graphics.Color.red(idle) - android.graphics.Color.red(fill()))
                        org.junit.Assert.assertTrue("$id fill must visibly change", changeInRed >= 8)
                        assertEquals(id, listOf(id), taps)
                    }
                    rule.mainClock.advanceTimeBy(200)
                    assertEquals(id, idle, fill())
                    taps.clear()
                }
            },
        )
    }

    @Test
    fun noteAndCalendarChecksTintOnlyTheCircleWithoutOpeningTheRow() {
        val line = RoomRichLine(
            kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK,
            toggle_selector_id = "note-check",
            spans = listOf(RoomRichSpan(text = "Walk")),
        )
        val task = RoomCalendarItem(
            kind = RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK, title = "Walk", selector_id = "task",
            check_selector_id = "calendar-check", start_minute = 480, end_minute = 540,
        )
        val day = RoomCalendarDay(day = "2026-11-02", items = listOf(task))
        val grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day))
        inBothThemes(
            content = {
                RoomRichText(listOf(line), taps::add, Modifier.padding(24.dp))
                CalendarGridCanvas(grid, taps::add, onCanvas = {})
            },
            check = {
                for (id in listOf("note-check", "calendar-check")) {
                    val node = rule.onNodeWithTag(id, useUnmergedTree = true).assertIsDisplayed()
                    val bounds = node.fetchSemanticsNode().boundsInRoot
                    val idle = sample(bounds)
                    node.performTouchInput { click() }
                    rule.mainClock.advanceTimeByFrame()
                    val pressed = sample(bounds)
                    assertNotEquals(id, idle["middle"], pressed["middle"])
                    assertEquals(id, idle["corner"], pressed["corner"])
                    rule.mainClock.advanceTimeBy(200)
                    assertEquals(id, idle, sample(bounds))
                    assertEquals(id, listOf(id), taps)
                    taps.clear()
                }
            },
        )
    }

    @Test
    fun quickTapsInTheMarginActivateEachControlWithoutShadingTheMargin() {
        val wrap = RoomAction(selector_id = "wrap", label = "This week", primary = true, enabled = true)
        val retry = RoomAction(selector_id = "retry", label = "Retry", enabled = true)
        inBothThemes(
            content = {
                RoomActionsBlock(RoomActions(actions = listOf(wrap), wrap = true), taps::add)
                KitSwitch(false, { taps += "switch" }, Modifier.testTag("switch"))
                TagChip(RoomChip(label = "Travel", selector_id = "travel"), taps::add)
                ChatPill(retry, taps::add)
            },
            check = {
                for (id in listOf("wrap", "switch", "travel", "retry")) {
                    val node = rule.onNodeWithTag(id).assertIsDisplayed()
                    val bounds = node.fetchSemanticsNode().boundsInRoot
                    val idle = sample(bounds)
                    node.performTouchInput { click(Offset(centerX, 1.dp.toPx())) }
                    rule.mainClock.advanceTimeByFrame()
                    val pressed = sample(bounds)
                    assertNotEquals("$id face", idle["middle"], pressed["middle"])
                    for (region in listOf("corner", "top edge", "bottom edge")) {
                        assertEquals("$id $region", idle[region], pressed[region])
                    }
                    rule.mainClock.advanceTimeBy(200)
                    assertEquals("$id release", idle, sample(bounds))
                    assertEquals(listOf(id), taps)
                    taps.clear()
                }
            },
        )
    }

    @Test
    fun bandAndUndoShareFeedbackWithoutPaintingTheOutsideOfThePill() {
        inBothThemes(
            content = {
                BandKey("House", "Home", "home", { taps += "home" })
                UndoPill("Undo", { taps += "undo" }, "undo")
            },
            check = {
                quickTaps("home")
                quickTaps("undo", tag = "undo-pill", unmerged = true)
            },
        )
    }

    @Test
    fun aLibraryTileShowsThePressWithoutStartingSelection() {
        val tile = RoomPhotoTile(selector_id = "photo", thumb = RoomThumb(ref = "photo-7"))
        val section = RoomPhotoSection(tiles = listOf(tile))
        val grid = RoomPhotoGrid(library = true, select_selector_id = "library/pick", sections = listOf(section))
        inBothThemes(
            content = { PhotoGridCanvas(grid, taps::add, onChange = {}, onCanvas = { taps += it.selector_id }) },
            check = { quickTaps("photo", rounded = false) },
        )
    }

    @Test
    fun aCalendarEventShowsFeedbackAcrossTheTimeBlock() {
        val event = RoomCalendarItem(title = "Walk", selector_id = "event", start_minute = 480, end_minute = 540)
        val day = RoomCalendarDay(day = "2026-11-02", items = listOf(event))
        val grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day))
        inBothThemes(
            content = { CalendarGridCanvas(grid, taps::add, onCanvas = {}) },
            check = { quickTaps("event") },
        )
    }
}
