package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomOption
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
class HealthVitalsChoiceTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun selectedMeasurementLabelFitsAtPhoneWidth() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomChoiceBlock(
                    choice = RoomChoice(
                        selector_id = "choice/vital",
                        label = "Measurement",
                        style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
                        options = listOf(
                            RoomOption(id = "weight_kg", label = "Weight"),
                            RoomOption(id = "blood_pressure", label = "Blood pressure"),
                            RoomOption(id = "glucose_mmol", label = "Blood glucose"),
                            RoomOption(id = "body_temp_c", label = "Body temperature", selected = true),
                        ),
                    ),
                    onChange = {},
                )
            }
        }

        val layouts = mutableListOf<TextLayoutResult>()
        val current = rule.onNodeWithTag("choice/vital-current", useUnmergedTree = true)
        current.assertTextEquals("Body temperature")
        rule.onNodeWithText("Measurement", useUnmergedTree = true).assertExists()
        current.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { action ->
            assertTrue(action(layouts))
        }
        rule.runOnIdle {
            val text = layouts.single()
            assertEquals(1, text.lineCount)
            assertTrue(text.getLineRight(0) <= text.size.width)
            assertEquals(text.layoutInput.text.length, text.getLineEnd(0))
            assertFalse(text.isLineEllipsized(0))
        }
    }
}
