package org.centraid.android.room.chat

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatBar
import centraid.core.v1.RoomChatGraph
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichSpan
import org.centraid.android.theme.CentraidTheme
import org.centraid.design.WidgetGround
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
class ChatGraphTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private val env = ChatEnv(taps::add, {}, ChatReader(), false)
    private lateinit var view: View
    private val night = WidgetGround.all.getValue("night")

    private fun action(id: String, label: String, enabled: Boolean = true) = RoomAction(selector_id = id, label = label, enabled = enabled)

    private val sleep = RoomChatGraph(
        ground = "night",
        figure = "7 h 12",
        caption = "last night",
        bars = listOf("T" to 500, "F" to 0, "S" to 1000, "S" to 800, "M" to 700, "T" to 700, "W" to 900).mapIndexed { at, (day, tall) ->
            RoomChatBar(label = day, height_milli = tall, absent = tall == 0, bright = at == 6)
        },
        earlier = action("earlier", "Earlier"),
        later = action("", "Later", enabled = false),
        spans = listOf(action("week", "Week").copy(primary = true), action("month", "Month"), action("year", "Year")),
        a11y_label = "Sleep by night, 29 October to 4 November",
    )

    private fun show(graph: RoomChatGraph = sleep, dark: Boolean = false, direction: LayoutDirection = LayoutDirection.Ltr, fontScale: Float = 1f) = rule.setContent {
        view = LocalView.current
        CentraidTheme(dark = dark) {
            CompositionLocalProvider(
                LocalLayoutDirection provides direction,
                LocalDensity provides Density(LocalDensity.current.density, fontScale),
            ) {
                val lead = RoomRichLine(spans = listOf(RoomRichSpan(text = "You slept 7 h 12 last night.")))
                ChatMessageView(RoomChatMessage(key = "a", text = "a", reply = RoomChatReply(lead = lead, graph = graph)), env)
            }
        }
    }

    private fun bounds(tag: String): Rect = rule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    private fun px(value: Int): Float = with(rule.density) { value.dp.toPx() }

    private fun pixel(x: Float, y: Float): Int = rule.runOnIdle { view.drawToBitmap() }.getPixel(x.toInt(), y.toInt())

    @Test
    fun theGraphIsReadInOneLineAndNeverBarByBar() {
        show()
        rule.onNodeWithTag("chat-graph-says").assertContentDescriptionEquals("7 h 12, last night, Sleep by night, 29 October to 4 November")
        rule.onAllNodesWithText("T").assertCountEquals(0)
        rule.onAllNodesWithText("7 h 12").assertCountEquals(0)
    }

    @Test
    fun theKeysMoveThroughTimeAndTheNewestHasNoLater() {
        show()
        rule.onNodeWithTag("week").assertIsSelected()
        rule.onNodeWithTag("month").assertIsNotSelected().assertTouchHeightIsEqualTo(48.dp)
        rule.onNodeWithTag("earlier").assertContentDescriptionEquals("Earlier").assertTouchHeightIsEqualTo(48.dp)
        rule.onNodeWithTag("chat-graph-later").assertContentDescriptionEquals("Later").assertIsNotEnabled().performClick()
        rule.onNodeWithTag("month").assertIsDisplayed().performClick()
        rule.onNodeWithTag("earlier").assertIsDisplayed().performClick()
        assertEquals(listOf("month", "earlier"), taps)
    }

    @Test
    fun theBarOfTheSentenceIsBrightAndADayWithoutDataIsAStub() {
        show()
        val bars = bounds("chat-graph-bars")
        val foot = bars.bottom - px(18)
        val step = (bars.width - px(26)) / 6
        fun middle(at: Int) = bars.left + px(13) + step * at
        assertEquals(px(124), foot - bars.top, 1f)
        assertEquals(night.accent, pixel(middle(6), foot - px(60)))
        assertEquals(night.bar, pixel(middle(2), bars.top + px(6)))
        assertEquals(night.bar, pixel(middle(0), foot - px(50)))
        assertEquals(night.ground, pixel(middle(0), foot - px(70)))
        assertEquals(night.ground, pixel(middle(1), foot - px(6)))
        assertNotEquals(night.ground, pixel(middle(1), foot - px(1)))
    }

    @Test
    fun rightToLeftPutsTheOldestBarAtTheRight() {
        show(direction = LayoutDirection.Rtl)
        val bars = bounds("chat-graph-bars")
        assertEquals(night.accent, pixel(bars.left + px(13), bars.bottom - px(60)))
        assertTrue(bounds("earlier").left > bounds("chat-graph-later").left)
        assertTrue(bounds("week").left > bounds("year").left)
        val drawn = mutableListOf<TextLayoutResult>()
        rule.onNodeWithTag("chat-lead").performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(drawn) }
        val words = drawn.single()
        assertTrue("7 h 12 is read as it is written", words.getBoundingBox(10).left < words.getBoundingBox(14).left)
        assertEquals(words.size.width.toFloat(), words.getLineRight(0), 2f)
    }

    @Test
    fun theColouredGroundStaysInTheDark() {
        show(dark = true)
        val card = bounds("chat-graph")
        assertEquals(night.ground, pixel(card.center.x, card.top + px(8)))
    }

    @Test
    fun atTheLargestTextTheGraphGivesWayAndTheSentenceGrows() {
        show(sleep.copy(figure = "₹1,23,45,67,890"), fontScale = 2f)
        assertEquals(px(72 + 18), bounds("chat-graph-bars").height, 1f)
        assertTrue(bounds("chat-lead").height > px(32))
        assertTrue(bounds("chat-graph-says").right <= bounds("earlier").left)
        rule.onNodeWithTag("month").assertTouchHeightIsEqualTo(48.dp)
    }
}
