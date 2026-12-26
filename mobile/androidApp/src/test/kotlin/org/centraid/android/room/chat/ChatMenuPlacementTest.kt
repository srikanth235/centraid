package org.centraid.android.room.chat

import androidx.activity.ComponentActivity
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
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
        menu = listOf(RoomAction(icon = "Refresh", label = "Try again", selector_id = "retry", enabled = true)),
        actions = listOf(RoomAction(icon = "Copy", label = "Copy", selector_id = "copy", enabled = true)),
    )

    private fun opensAt(tag: String, label: String, atEnd: Boolean = false) {
        val button = rule.onNodeWithTag(tag)
        button.performTouchInput { click() }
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
    fun moreOpensEvenWhenTheMessageOnlyHasCardsAndActions() {
        rule.setContent {
            CentraidTheme(dark = false) {
                ChatMessageView(message.copy(text = "", items = listOf(RoomChatItem(title = "Lunch"))), env)
            }
        }
        opensAt("chat-more-recent", "Try again")
        assertEquals(listOf("retry"), actions)
    }

    @Test
    fun moreAndHoldingAnAnswerEachOpenOneMenu() {
        rule.setContent {
            CentraidTheme(dark = false) {
                ChatMessageView(message, env)
            }
        }
        opensAt("chat-more-recent", "Try again")
        rule.onNodeWithTag("chat-answer").performTouchInput { longClick() }
        rule.onNodeWithText("Try again").performClick()
        assertEquals(listOf("retry", "retry"), actions)
    }
}
