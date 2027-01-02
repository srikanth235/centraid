package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomProse
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichSpan
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class DocTextTapTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val taps = mutableListOf<String>()
    private val events = mutableListOf<RoomCanvasEvent>()

    private fun show(prose: RoomProse) {
        rule.setContent {
            CentraidTheme { RoomProseBlock(prose, onTap = { taps += it }, onCanvas = { events += it }) }
        }
    }

    private fun touch(x: Float, y: Float) {
        val at = with(rule.density) { Offset(x * density, y * density) }
        rule.onNodeWithTag("body/open").performTouchInput {
            down(at)
            up()
        }
    }

    @Test
    fun aTapOnFormattedWordsSendsItsLineAndPlace() {
        val lines = listOf("Rake the bed", "Plant six melons").mapIndexed { line, text -> RoomRichLine(source_line = line, spans = listOf(RoomRichSpan(text = text))) }
        show(RoomProse(text = "Rake the bed\nPlant six melons", rich = lines, edit_selector_id = "body/open"))
        touch(17f, 20f)
        touch(300f, 50f)
        rule.runOnIdle {
            assertEquals(listOf("body/open", "body/open"), events.map { it.selector_id })
            assertEquals(listOf(0 to 0, 1 to "Plant six melons".length), events.map { it.prose_tap!!.line to it.prose_tap!!.within })
            assertEquals(emptyList<String>(), taps)
        }
    }

    @Test
    fun aTapUnderTheWordsAndAScreenReaderOpenThemWithoutAPlace() {
        show(RoomProse(text = "Milk", edit_selector_id = "body/open"))
        touch(40f, 100f)
        rule.onNodeWithTag("body/open").performSemanticsAction(SemanticsActions.OnClick)
        rule.runOnIdle {
            assertEquals(listOf("body/open", "body/open"), taps)
            assertEquals(emptyList<RoomCanvasEvent>(), events)
        }
    }
}
