package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomMoment
import centraid.core.v1.RoomMomentKind
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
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
@Config(qualifiers = "w360dp-h740dp-xhdpi", sdk = [34])
class RoomRepeatSheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun ends(selected: String) = RoomField(
        selector_id = "field/repeat_ends",
        choice = RoomChoice(
            selector_id = "field/repeat_ends",
            label = "Ends",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_RADIO,
            options = listOf("never" to "Never", "on" to "On a date", "after" to "After")
                .map { (id, label) -> RoomOption(id = id, label = label, selected = id == selected) },
        ),
    )

    private fun show(vararg fields: RoomField, onChange: (RoomChange) -> Unit = {}) = rule.setContent {
        CentraidTheme(dark = false) {
            RoomFormBlock(form = RoomForm(fields = fields.toList()), onTap = {}, onChange = onChange)
        }
    }

    @Test
    fun theCountStandsInTheRowThatIsChosen() {
        show(
            ends("after"),
            RoomField(
                selector_id = "field/count",
                label = "After",
                suffix = "times",
                inline_with_previous = true,
                text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_NUMBER, value_ = "10"),
            ),
        )
        rule.onNodeWithTag("field/count-input", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("times", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun theEndDateStandsInTheRowThatIsChosen() {
        show(
            ends("on"),
            RoomField(
                selector_id = "field/until",
                label = "On a date",
                inline_with_previous = true,
                moment = RoomMoment(
                    kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY,
                    value_ = "2026-12-31",
                    day_label = "Thu 31 Dec",
                ),
            ),
        )
        rule.onNodeWithTag("field/until-day", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun theWeekIsSevenEqualKeysAndAKeyPicksItsDay() {
        val names = listOf("Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat")
        val changes = mutableListOf<RoomChange>()
        show(
            RoomField(
                selector_id = "field/weekday",
                choice = RoomChoice(
                    selector_id = "field/weekday",
                    label = "On",
                    style = RoomChoiceStyle.ROOM_CHOICE_STYLE_DAYS,
                    options = names.map { RoomOption(id = it, label = it, selected = it == "Thu") },
                ),
            ),
            onChange = { changes += it },
        )
        val keys = names.map { rule.onNodeWithTag("field/weekday-$it").getUnclippedBoundsInRoot() }
        val pixel = with(rule.density) { 1.toDp() }
        assertTrue(keys.maxOf { it.width } - keys.minOf { it.width } <= pixel)
        assertTrue(keys.all { it.height >= 48.dp })
        rule.onNodeWithTag("field/weekday-Mon").performClick()
        rule.runOnIdle { assertEquals(listOf("Mon"), changes.map { it.option }) }
    }
}
