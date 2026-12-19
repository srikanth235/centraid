package dev.centraid.android.room.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import centraid.core.v1.Room
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomFailed
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSearch
import dev.centraid.android.theme.CentraidTheme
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
class ChatDrawerTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun drawerWaitsForTheInputSelectorAndDisplaysSearchStates() {
        val taps = mutableListOf<String>()
        val changes = mutableListOf<RoomChange>()
        val room = mutableStateOf(Room(search = RoomSearch(selector_id = "search"), ready = RoomReady()))
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomChatDrawer(room.value, taps::add, changes::add, {})
            }
        }
        rule.onNodeWithTag("search").performClick().performTextInput("Lis")
        val open = RoomSearch(
            open_ = true,
            selector_id = "search/input/1",
            close_selector_id = "search/close",
            accepted_seq = 3,
            recent = listOf(RoomRow(selector_id = "recent", title = "Paris")),
        )
        rule.runOnIdle {
            assertEquals(listOf("search"), taps)
            assertTrue(changes.isEmpty())
            room.value = Room(search = open, ready = RoomReady())
        }
        rule.onNodeWithTag("recent").assertIsDisplayed()
        rule.runOnIdle {
            assertEquals(RoomChange(selector_id = open.selector_id, text = "Lis", seq = 4), changes.single())
            room.value = Room(
                search = open.copy(
                    term = "Lis",
                    accepted_seq = 4,
                    recent = emptyList(),
                    corrected = "Including Lisbon",
                    feedback = "Searching",
                    ask = RoomRow(selector_id = "ask", title = "Ask about Lis"),
                ),
                ready = RoomReady(),
            )
        }
        rule.onNodeWithTag("search-corrected").assertIsDisplayed()
        rule.onNodeWithTag("search-feedback").assertIsDisplayed()
        rule.onNodeWithTag("ask").performClick()
        rule.runOnIdle {
            assertEquals("ask", taps.last())
            room.value = Room(search = open, failed = RoomFailed(sentence = "Search failed", retry_selector_id = "retry"))
        }
        rule.onNodeWithText("Search failed").assertIsDisplayed()
        rule.onNodeWithTag("recent").assertDoesNotExist()
    }
}
