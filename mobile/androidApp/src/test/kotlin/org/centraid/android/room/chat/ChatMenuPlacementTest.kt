package org.centraid.android.room.chat

import androidx.activity.ComponentActivity
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichSpan
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class ChatMenuPlacementTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val actions = mutableListOf<String>()
    private val env = ChatEnv(actions::add, {}, ChatReader(), false)
    private val message = RoomChatMessage(
        key = "recent",
        text = "Last week",
        reply = RoomChatReply(lead = RoomRichLine(spans = listOf(RoomRichSpan(text = "Last week")))),
        menu = listOf(RoomAction(icon = "Refresh", label = "Try again", selector_id = "retry", enabled = true)),
    )

    private fun opensAt(tag: String, label: String, atEnd: Boolean = false, touch: TouchInjectionScope.() -> Unit = { click() }) {
        val button = rule.onNodeWithTag(tag)
        button.performTouchInput(touch)
        val option = rule.onNodeWithText(label)
        val anchor = button.fetchSemanticsNode().layoutInfo.coordinates
        val root = option.fetchSemanticsNode().layoutInfo.coordinates.findRootCoordinates()
        rule.runOnIdle {
            val left = anchor.positionOnScreen().x
            val right = left + anchor.size.width
            val start = root.positionOnScreen().x
            val end = start + root.size.width
            val tolerance = with(rule.density) { 16.dp.toPx() }
            val anchored = kotlin.math.abs(end - right) <= tolerance ||
                kotlin.math.abs(start - if (atEnd) right else left) <= tolerance
            assertTrue("button $left..$right, popup $start..$end", anchored)
        }
        option.performClick()
    }

    @Test
    fun titleMenuOpensAtTheArrow() {
        val item = RoomMenuItem(selector_id = "rename", label = "Rename", enabled = true)
        val menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(item))))
        rule.setContent {
            CentraidTheme(dark = false) {
                ChatHeader(RoomHeader(title = "All my reminders for next week", title_menu = menu), actions::add)
            }
        }
        opensAt("chat-title", "Rename", atEnd = true)
        assertEquals(listOf("rename"), actions)
    }

    @Test
    fun holdingTheSentenceOpensTheMenuAndNoKeyStandsUnderIt() {
        rule.setContent { CentraidTheme(dark = false) { ChatMessageView(message, env) } }
        rule.onAllNodes(hasClickAction()).assertCountEquals(0)
        opensAt("chat-lead", "Try again") { longClick() }
        assertEquals(listOf("retry"), actions)
    }

    @Test
    fun holdingAnAnswerThatDidNotFinishOpensTheSameMenu() {
        rule.setContent {
            CentraidTheme(dark = false) { ChatMessageView(message.copy(text = "", reply = null, ended = RoomChatEnded("Didn't finish.", failed = true)), env) }
        }
        opensAt("chat-ended", "Try again") { longClick(Offset(1f, centerY)) }
        assertEquals(listOf("retry"), actions)
    }
}
