package org.centraid.android.room.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatChangeField
import centraid.core.v1.RoomChatChangeRow
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomMark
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
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class ChatChangeTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private val env = ChatEnv(taps::add, {}, ChatReader(), false)
    private val dismiss = RoomAction(selector_id = "dismiss", label = "Not now", icon = "X", enabled = true)
    private val tick = RoomMark(check = RoomCheck(hue_key = "app.reminders"))

    private fun confirm(label: String) = RoomAction(selector_id = "confirm", label = label, enabled = true)

    private fun message(asks: String, change: RoomChatChange? = null) = RoomChatMessage(
        key = "a", text = asks, change = change, reply = RoomChatReply(lead = RoomRichLine(spans = listOf(RoomRichSpan(text = asks)))),
    )

    private fun show(direction: LayoutDirection = LayoutDirection.Ltr, fontScale: Float = 1f, message: () -> RoomChatMessage) = rule.setContent {
        CentraidTheme(dark = false) {
            CompositionLocalProvider(
                LocalLayoutDirection provides direction,
                LocalDensity provides Density(LocalDensity.current.density, fontScale),
            ) { ChatMessageView(message(), env) }
        }
    }

    private fun tap(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().performClick()

    private fun bounds(tag: String): Rect = rule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    private fun boundsOf(text: String): Rect = rule.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot

    private val card = RoomChatChange(
        rows = listOf(RoomChatChangeRow(title = "Bring Ana a card", mark = tick, a11y_label = "Bring Ana a card")),
        fields = listOf(
            RoomChatChangeField(label = "Add a time", a11y_label = "Time", icon = "CalendarBlank", missing = true, selector_id = "time"),
            RoomChatChangeField(
                label = "Errands", a11y_label = "List", icon = "List",
                menu = RoomMenu(
                    selector_id = "lists",
                    sections = listOf(RoomMenuSection(items = listOf(RoomMenuItem(selector_id = "list/home", label = "Home", enabled = true)))),
                ),
            ),
            RoomChatChangeField(label = "Every week", a11y_label = "Repeats"),
        ),
        confirm = confirm("Add"),
        dismiss = dismiss,
    )

    @Test
    fun oneChangeHasItsDetailsAsKeysOneMainKeyAndACross() {
        show { message("Add this reminder?", card) }
        rule.onNodeWithTag("chat-lead").assertTextEquals("Add this reminder?")
        rule.onNodeWithTag("chat-change-title").assertContentDescriptionEquals("Bring Ana a card").assertHasNoClickAction()
        rule.onNodeWithTag("time").assertContentDescriptionEquals("Time, Add a time")
        rule.onNodeWithTag("lists").assertContentDescriptionEquals("List, Errands")
        rule.onNodeWithTag("chat-field").assertContentDescriptionEquals("Repeats, Every week").assertHasNoClickAction()
        rule.onNodeWithTag("dismiss").assertContentDescriptionEquals("Not now")
        listOf("time", "lists", "confirm", "dismiss").forEach { assertTrue(it, bounds(it).height >= with(rule.density) { 48.dp.toPx() }) }
        tap("time")
        tap("lists")
        rule.onNodeWithText("Home").performClick()
        tap("confirm")
        tap("dismiss")
        assertEquals(listOf("time", "list/home", "confirm", "dismiss"), taps)
    }

    @Test
    fun aChangeThatStillNeedsADetailCannotBeConfirmed() {
        val needs = mutableStateOf(true)
        show { message("When?", card.copy(confirm = confirm("Add").copy(enabled = !needs.value))) }
        rule.onNodeWithTag("confirm").assertIsNotEnabled().performClick()
        assertTrue(taps.isEmpty())
        rule.runOnIdle { needs.value = false }
        rule.onNodeWithTag("confirm").assertIsEnabled()
    }

    private fun move(leftOut: Set<Int> = emptySet()) = RoomChatChange(
        rows = listOf("Renew passport" to "Sun", "Send the invoice" to "Tue").mapIndexed { at, (title, day) ->
            RoomChatChangeRow(title = title, mark = tick, before = day, after = "Thu", selector_id = "row/$at", left_out = at in leftOut, a11y_label = "$title, $day → Thu")
        },
        confirm = confirm("Move ${2 - leftOut.size}"),
        dismiss = dismiss,
    )

    @Test
    fun severalChangesAreTickedOneByOneAndTheCrossStandsByTheSentence() {
        val leftOut = mutableStateOf(emptySet<Int>())
        show { message("These two move to Thursday.", move(leftOut.value)) }
        rule.onNodeWithTag("row/0").assertIsOn().assertContentDescriptionEquals("Renew passport, Sun → Thu")
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Checkbox))
        tap("row/1")
        assertEquals(listOf("row/1"), taps)
        rule.runOnIdle { leftOut.value = setOf(1) }
        rule.onNodeWithTag("row/1").assertIsOff()
        rule.onNodeWithTag("confirm").assertTextEquals("Move 1")
        assertTrue(bounds("dismiss").bottom <= bounds("chat-change").top + with(rule.density) { 12.dp.toPx() })
        assertTrue(bounds("dismiss").left >= bounds("chat-lead").right)
        tap("dismiss")
        assertEquals(listOf("row/1", "dismiss"), taps)
    }

    @Test
    fun whatCannotBeLeftOutIsOnlyShownWithTheRestCounted() {
        show {
            message(
                "Make these changes?",
                RoomChatChange(
                    rows = listOf(RoomChatChangeRow(title = "Lunch with Ana", mark = tick, details = listOf("Starts at 12:30"), a11y_label = "Lunch with Ana, Starts at 12:30")),
                    remaining = "And 4 more changes", confirm = confirm("Save 5"), dismiss = dismiss,
                ),
            )
        }
        rule.onNodeWithText("And 4 more changes").assertIsDisplayed()
        rule.onNode(SemanticsMatcher.expectValue(SemanticsProperties.ContentDescription, listOf("Lunch with Ana, Starts at 12:30"))).assertHasNoClickAction()
        assertTrue(bounds("dismiss").left >= bounds("chat-lead").right)
    }

    @Test
    fun whenItIsSettledTheResultIsReadInTheSamePlace() {
        val settled = mutableStateOf(false)
        show { if (settled.value) message("Moved two reminders to Thursday.") else message("These two move to Thursday.", move()) }
        rule.onNodeWithTag("chat-lead").assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.LiveRegion))
        rule.runOnIdle { settled.value = true }
        rule.onNodeWithTag("chat-change").assertDoesNotExist()
        rule.onNodeWithTag("chat-lead").assertTextEquals("Moved two reminders to Thursday.")
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
    }

    @Test
    fun rightToLeftGoesFromTheRight() {
        show(LayoutDirection.Rtl) { message("Move it?", move()) }
        assertTrue(boundsOf("Sun").right < boundsOf("Renew passport").left)
        val after = rule.onAllNodesWithText("Thu", useUnmergedTree = true).onFirst().fetchSemanticsNode().boundsInRoot
        assertTrue(after.right < boundsOf("Sun").left)
        assertTrue(bounds("dismiss").right <= bounds("chat-lead").left)
    }

    @Test
    fun atTheLargestTextTheDaysStandUnderTheName() {
        show(fontScale = 2f) {
            message("Move it?", move().copy(rows = move().rows.take(1), remaining = "And 1 more change"))
        }
        assertTrue(boundsOf("Sun").top >= boundsOf("Renew passport").bottom)
    }
}
