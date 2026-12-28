package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "en-rUS-w411dp-h891dp-xhdpi", sdk = [34])
class RoomFormFocusTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val changes = mutableListOf<RoomChange>()
    private val name = field("name")
    private val org = field("org")
    private val role = field("role")
    private val fields = mutableStateOf(listOf(name, org, role))

    private fun field(name: String) = RoomField(
        selector_id = "field/$name",
        label = name,
        text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_LINE, row = true),
    )

    private fun startTyping() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomFormBlock(RoomForm(fields = fields.value), {}, changes::add)
            }
        }
        rule.onNodeWithTag("field/org-input").performTouchInput { click() }.performTextInput("K")
        rule.onNodeWithTag("field/org-input").assertIsFocused()
    }

    @Test
    fun typingFollowsTheFieldWhenItsRowMoves() {
        startTyping()
        rule.runOnIdle { fields.value = listOf(name, role, org) }
        rule.onNodeWithTag("field/org-input").assertIsFocused().performTextInput("ite Works")
        rule.onNodeWithTag("field/org-input").assertTextEquals("Kite Works")
        rule.onNodeWithTag("field/role-input").assertIsNotFocused()
        assertEquals(listOf("field/org", "field/org"), changes.map { it.selector_id })
    }

    @Test
    fun aReplacementFieldDoesNotInheritFocusUnlessRequested() {
        startTyping()
        rule.runOnIdle { fields.value = listOf(name, role) }
        rule.onNodeWithTag("field/role-input").assertIsNotFocused()
        rule.runOnIdle { fields.value = listOf(name, role.copy(focused = true)) }
        rule.onNodeWithTag("field/role-input").assertIsFocused()
    }

    @Test
    fun unnamedRowsDoNotStealTheActiveTextField() {
        val unnamed = RoomField(text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_LINE, row = true))
        fields.value = listOf(unnamed, org, unnamed)
        startTyping()
        rule.runOnIdle { fields.value = listOf(unnamed, unnamed, org) }
        rule.onNodeWithTag("field/org-input").assertIsFocused().assertTextEquals("K")
    }
}
