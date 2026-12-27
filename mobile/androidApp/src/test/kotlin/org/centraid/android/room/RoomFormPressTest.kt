package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.LocalIndication
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomItemPick
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomToggle
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.PressHighlight
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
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
class RoomFormPressTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val changes = mutableListOf<RoomChange>()
    private val taps = mutableListOf<String>()
    private lateinit var view: View

    private fun show(form: RoomForm) {
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalIndication provides PressHighlight(Color.Magenta)) {
                    RoomFormBlock(form, taps::add, changes::add)
                }
            }
        }
    }

    private fun checkPress(id: String) {
        val row = rule.onNodeWithTag(id)
        val bounds = row.fetchSemanticsNode().boundsInRoot
        val card = rule.onNodeWithTag("block-form").fetchSemanticsNode().boundsInRoot
        assertEquals(card.left, bounds.left, 1f)
        assertEquals(card.right, bounds.right, 1f)
        row.performTouchInput { down(Offset(3.dp.toPx(), centerY)) }
        val held = rule.runOnIdle { view.drawToBitmap() }
        for (x in card.left.toInt() + 1 until card.right.toInt() - 1) {
            assertEquals("pressed pixel at x=$x", Color.Magenta.toArgb(), held.getPixel(x, bounds.center.y.toInt()))
        }
        row.performTouchInput { cancel() }
        assertTrue(changes.isEmpty() && taps.isEmpty())
    }

    private fun checkMenu(icon: Boolean) {
        val choice = RoomChoice(
            selector_id = "field/calendar/choice",
            label = "Calendar",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
            options = listOf(RoomOption(id = "home", label = "Home", selected = true), RoomOption(id = "work", label = "Work")),
        )
        val glyph = if (icon) RoomGlyph(icon = "CalendarBlank", hue_key = "app.calendar") else null
        show(RoomForm(fields = listOf(RoomField(selector_id = "field/calendar", choice = choice, icon = glyph)), stacked = icon))
        checkPress(choice.selector_id)
        val row = rule.onNodeWithTag(choice.selector_id)
        row.performTouchInput { click(Offset(if (icon) 28.dp.toPx() else 2.dp.toPx(), centerY)) }
        val option = rule.onNodeWithTag("field/calendar/choice-work")
        val trigger = row.fetchSemanticsNode().layoutInfo.coordinates
        val menu = option.fetchSemanticsNode().layoutInfo.coordinates
        rule.runOnIdle {
            val inset = with(rule.density) { ((if (icon) 12.dp else KitGeometry.CARD_INSET) + 16.dp).toPx() }
            assertEquals(trigger.positionOnScreen().x + trigger.size.width - inset, menu.positionOnScreen().x + menu.size.width, 2f)
        }
        option.performClick()
        assertEquals(choice.selector_id, changes.single().selector_id)
        assertEquals("work", changes.single().option)
    }

    @Test fun flatMenuCoversTheCardAndKeepsItsArrowAnchor() = checkMenu(false)

    @Test fun stackedMenuIncludesTheGlyphAndKeepsItsArrowAnchor() = checkMenu(true)

    @Test
    fun singlePickAndDisclosureCoverTheInsetsWhileClearAndSwitchStayIndependent() {
        val pick = RoomField(selector_id = "field/pick", label = "Person", item = RoomItemPick(display = "Jasper"))
        val clear = pick.copy(selector_id = "field/other", item = RoomItemPick(display = "Ruby", clear_selector_id = "clear"))
        val more = RoomField(selector_id = "field/more", label = "More", toggle = RoomToggle(disclosure = true))
        val toggle = RoomField(selector_id = "field/flag", label = "Enable", toggle = RoomToggle())
        show(RoomForm(fields = listOf(pick, clear, more, toggle)))
        checkPress(pick.selector_id)
        checkPress(more.selector_id)
        rule.onNodeWithTag(pick.selector_id).assertHasClickAction().performTouchInput { click(Offset(2.dp.toPx(), centerY)) }
        rule.onNodeWithTag("clear").performClick()
        assertEquals(listOf("field/pick", "clear"), taps)
        rule.onNodeWithTag(more.selector_id).performTouchInput { click(Offset(right - 2.dp.toPx(), centerY)) }
        rule.onNodeWithTag("field/flag-switch").performClick()
        assertEquals(listOf("field/more", "field/flag"), changes.map { it.selector_id })
    }
}
