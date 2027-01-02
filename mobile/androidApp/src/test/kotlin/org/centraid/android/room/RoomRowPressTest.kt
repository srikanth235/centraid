package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomToggle
import androidx.compose.foundation.LocalIndication
import org.centraid.android.kit.PressHighlight
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomRowPressTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private val apps = RoomRow(
        title = "Connected apps",
        selector_id = "row/apps",
        mark = RoomMark(glyph = RoomGlyph(icon = "Smartphone", hue_key = "graphite")),
        chevron = true,
    )

    @Test
    fun quickInboxTapsTintBothEdgesAndTheMarkOnTheFirstFrame() {
        lateinit var view: View
        val inbox = apps.copy(
            selector_id = "list/inbox",
            title = "Inbox",
            mark = RoomMark(glyph = RoomGlyph(icon = "Inbox", hue_key = "graphite")),
            trailing = "1",
        )
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                GroupedRow(true, false) { RoomRowBlock(inbox, taps::add, hairline = false) }
            }
        }
        val key = rule.onNodeWithTag(inbox.selector_id)
        val bounds = key.fetchSemanticsNode().boundsInRoot
        val idle = rule.runOnIdle { view.drawToBitmap() }
        rule.mainClock.autoAdvance = false
        for (side in listOf(0.1f, 0.9f)) {
            key.performTouchInput { click(Offset(width * side, centerY)) }
            rule.mainClock.advanceTimeByFrame()
            val down = rule.runOnIdle { view.drawToBitmap() }
            val y = bounds.center.y.toInt()
            for (x in listOf(4, 44, bounds.center.x.toInt(), bounds.right.toInt() - 4)) {
                assertNotEquals("inbox at x=$x", idle.getPixel(x, y), down.getPixel(x, y))
            }
            rule.mainClock.advanceTimeBy(200)
            val up = rule.runOnIdle { view.drawToBitmap() }
            assertEquals(idle.getPixel(4, y), up.getPixel(4, y))
        }
        assertEquals(List(2) { inbox.selector_id }, taps)
    }

    @Test
    fun appsAndLockerShowThePressAcrossTheWholeCardAndIncludeBothEnds() {
        lateinit var view: View
        val changes = mutableListOf<RoomChange>()
        val locker = RoomChoice(
            selector_id = "choice/locker-lock",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
            label = "Lock Locker",
            mark = RoomMark(glyph = RoomGlyph(icon = "Lock", hue_key = "app.locker")),
            options = listOf(RoomOption(id = "now", label = "Immediately", selected = true), RoomOption(id = "minute", label = "After a minute")),
        )
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalIndication provides PressHighlight(Color.Magenta)) {
                    Column {
                        GroupedRow(true, true, Modifier.testTag("apps-card")) {
                            RoomRowBlock(apps, taps::add, hairline = false)
                        }
                        RoomChoiceBlock(locker, changes::add)
                    }
                }
            }
        }
        val card = rule.onNodeWithTag("apps-card")
        val choice = rule.onNodeWithTag(locker.selector_id)
        val action = rule.onNodeWithTag(apps.selector_id).assertHasClickAction()
        assertEquals(card.fetchSemanticsNode().boundsInRoot, action.fetchSemanticsNode().boundsInRoot)
        for (node in listOf(card, choice)) {
            val bounds = node.fetchSemanticsNode().boundsInRoot
            val y = bounds.center.y.toInt()
            node.performTouchInput { down(center) }
            val held = rule.runOnIdle { view.drawToBitmap() }
            for (x in bounds.left.toInt() + 1 until bounds.right.toInt() - 1) {
                assertEquals("pressed pixel at x=$x", Color.Magenta.toArgb(), held.getPixel(x, y))
            }
            node.performTouchInput { cancel() }
            val released = rule.runOnIdle { view.drawToBitmap() }
            assertNotEquals(Color.Magenta.toArgb(), released.getPixel(bounds.center.x.toInt(), y))
        }
        assertTrue(taps.isEmpty() && changes.isEmpty())
        card.performTouchInput { click(Offset(2.dp.toPx(), centerY)) }
        card.performTouchInput { click(Offset(28.dp.toPx(), centerY)) }
        card.performTouchInput { click(Offset(right - 19.dp.toPx(), centerY)) }
        action.performClick()
        assertEquals(List(4) { apps.selector_id }, taps)
        choice.performTouchInput { click(Offset(28.dp.toPx(), centerY)) }
        val option = rule.onNodeWithTag("choice/locker-lock-minute")
        val rowCoords = choice.fetchSemanticsNode().layoutInfo.coordinates
        val menuCoords = option.fetchSemanticsNode().layoutInfo.coordinates
        rule.runOnIdle {
            val rowEnd = rowCoords.positionOnScreen().x + rowCoords.size.width
            val menuEnd = menuCoords.positionOnScreen().x + menuCoords.size.width
            // The coordinates refer to the option content inside its horizontal padding.
            assertEquals("options open by the value and arrows", rowEnd - with(rule.density) { 16.dp.toPx() }, menuEnd, 2f)
        }
        option.performClick()
        assertEquals(locker.selector_id, changes.single().selector_id)
        assertEquals("minute", changes.single().option)
    }

    @Test
    fun stackedChoiceAnchorsToTheTrailingArrowInRightToLeftLayouts() {
        val choice = RoomChoice(
            selector_id = "choice/time",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
            label = "Time",
            options = listOf(RoomOption(id = "now", label = "Immediately", selected = true)),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalStackedFields provides true, LocalLayoutDirection provides LayoutDirection.Rtl) {
                    RoomChoiceBlock(choice, {})
                }
            }
        }
        val row = rule.onNodeWithTag(choice.selector_id)
        row.performTouchInput { click() }
        val rowCoords = row.fetchSemanticsNode().layoutInfo.coordinates
        val option = rule.onNodeWithTag("choice/time-now").fetchSemanticsNode().layoutInfo.coordinates
        rule.runOnIdle {
            val inset = with(rule.density) { 16.dp.toPx() }
            assertEquals(rowCoords.positionOnScreen().x + inset, option.positionOnScreen().x, 2f)
        }
    }

    @Test
    fun nestedControlsKeepTheirOwnTouchesAndTheRowKeepsItsSpokenLabelAndSelection() {
        val task = RoomRow(
            selector_id = "task",
            title = "Pay rent",
            a11y_label = "Pay rent, today",
            mark = RoomMark(check = RoomCheck(selector_id = "complete")),
            info_selector_id = "info",
            info_label = "Details",
        )
        val alerts = RoomRow(selector_id = "alerts", title = "Alerts", toggle = RoomToggle(on = true), toggle_selector_id = "switch")
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    RoomRowBlock(task, taps::add)
                    RoomRowBlock(alerts, taps::add)
                    RoomRowBlock(apps.copy(picking = true, selected = true), taps::add)
                }
            }
        }
        rule.onNodeWithTag("complete").assertContentDescriptionEquals(task.title).performTouchInput { click() }
        rule.onNodeWithTag("info").assertContentDescriptionEquals(task.info_label).performTouchInput { click() }
        rule.onNodeWithTag("alerts-toggle").assertIsOn().performTouchInput { click() }
        rule.onNodeWithTag("task").assertContentDescriptionEquals(task.a11y_label).performTouchInput { click() }
        rule.onNodeWithTag(apps.selector_id).assertIsSelected().performTouchInput { click(Offset(26.dp.toPx(), centerY)) }
        assertEquals(listOf("complete", "info", "switch", "task", apps.selector_id), taps)
    }

    @Test
    fun informationalRowsStayPassiveAndMenuRowsKeepOneTapHandler() {
        val menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(RoomMenuItem(selector_id = "star", label = "Star", enabled = true)))))
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    RoomRowBlock(apps.copy(informational = true), taps::add)
                    GroupedRow(true, true, Modifier.testTag("menu-card")) {
                        RoomRowBlock(apps.copy(selector_id = "menu-row", menu = menu), taps::add)
                    }
                }
            }
        }
        rule.onNodeWithTag(apps.selector_id).assertHasNoClickAction().performTouchInput { click() }
        rule.onNodeWithTag("menu-card").performTouchInput { click(Offset(28.dp.toPx(), centerY)) }
        assertEquals(listOf("menu-row"), taps)
    }
}
