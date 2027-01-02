package org.centraid.android.room.chat

import android.content.Intent
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatPart
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomChatVersions
import centraid.core.v1.RoomInitials
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichSpan
import org.centraid.android.kit.appAccent
import org.centraid.android.room.LocalSearchPhotoPaths
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ChatMenuTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private val env = ChatEnv(taps::add, {}, ChatReader(), false)
    private lateinit var view: View
    private var ink = Color.Unspecified

    private fun action(id: String, label: String, icon: String = "") = RoomAction(selector_id = id, label = label, icon = icon, enabled = true)

    private fun line(text: String) = RoomRichLine(spans = listOf(RoomRichSpan(text = text)))

    private val copy = action("copy", "Copy", "Copy")
    private val again = action("again", "Try again", "Refresh")
    private val answer = RoomChatMessage(
        key = "a", text = "You slept 7 h 12.", reply = RoomChatReply(lead = line("You slept 7 h 12.")),
        menu = listOf(copy, again), select_text_label = "Select text", share_label = "Share", read_aloud_label = "Read aloud",
    )

    private fun show(dark: Boolean = false, direction: LayoutDirection = LayoutDirection.Ltr, fontScale: Float = 1f, message: () -> RoomChatMessage) =
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = dark) {
                ink = appAccent("").fill
                CompositionLocalProvider(
                    LocalLayoutDirection provides direction,
                    LocalDensity provides Density(LocalDensity.current.density, fontScale),
                ) { ChatMessageView(message(), env) }
            }
        }

    private fun spoken(tag: String): List<CustomAccessibilityAction> =
        rule.onNodeWithTag(tag).fetchSemanticsNode().config.getOrNull(SemanticsActions.CustomActions).orEmpty()

    private fun say(tag: String, label: String) = rule.runOnUiThread { spoken(tag).single { it.label == label }.action() }

    private fun bounds(tag: String): Rect = rule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    private fun layoutOf(text: String): TextLayoutResult = mutableListOf<TextLayoutResult>().also { drawn ->
        rule.onNodeWithText(text, useUnmergedTree = true).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(drawn) }
    }.single()

    @Test
    fun theSentenceCarriesTheMenuForAScreenReaderAndNoKeyStandsUnderIt() {
        show { answer }
        rule.onAllNodes(hasClickAction()).assertCountEquals(0)
        assertEquals(listOf("Copy", "Select text", "Try again", "Share"), spoken("chat-lead").map { it.label })
        say("chat-lead", "Copy")
        say("chat-lead", "Try again")
        assertEquals(listOf("copy", "again"), taps)
        say("chat-lead", "Share")
        val sent = shadowOf(rule.activity).nextStartedActivity.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        assertEquals("You slept 7 h 12.", sent?.getStringExtra(Intent.EXTRA_TEXT))
        say("chat-lead", "Select text")
        rule.onNodeWithTag("chat-select-text").assertIsDisplayed()
    }

    @Test
    fun holdingWithAScreenReaderOpensTheSameMenu() {
        show { answer }
        rule.onNodeWithTag("chat-lead").performSemanticsAction(SemanticsActions.OnLongClick)
        rule.onNodeWithText("Try again").performClick()
        assertEquals(listOf("again"), taps)
    }

    @Test
    fun theQuestionCarriesCopyAndEdit() {
        show { RoomChatMessage(key = "q", mine = true, text = "How did I sleep?", menu = listOf(copy, action("edit", "Edit", "Pencil"))) }
        assertEquals(listOf("Copy", "Edit"), spoken("chat-question").map { it.label })
        say("chat-question", "Edit")
        assertEquals(listOf("edit"), taps)
    }

    @Test
    fun aMessageOffersItsMenuOnlyOnce() {
        show {
            answer.copy(
                reply = null, parts = listOf(RoomChatPart(prose = listOf(line("Lemon rice takes")))),
                ended = RoomChatEnded("Stopped"),
            )
        }
        assertTrue(spoken("chat-talk").isNotEmpty())
        rule.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CustomActions)).assertCountEquals(1)
    }

    @Test
    fun aHoldWhileTheAnswerIsStillComingOpensNothingLater() {
        var message by mutableStateOf(RoomChatMessage(key = "a", streaming = true, looking = "Looking in Health…"))
        show { message }
        rule.onNodeWithTag("chat-looking").performTouchInput { longClick() }
        message = answer
        rule.onNodeWithTag("chat-lead").assertIsDisplayed()
        rule.onAllNodesWithTag("chat-menu-Core").assertCountEquals(0)
    }

    @Test
    fun anOpenMenuStaysWithItsAnswerWhenEarlierMessagesArrive() {
        fun turn(at: Int) = listOf(
            RoomChatMessage(key = "q$at", mine = true, text = "Question $at"),
            answer.copy(key = "a$at", text = "Answer $at", reply = RoomChatReply(lead = line("Answer $at")), menu = listOf(action("again$at", "Try again"))),
        )
        var thread by mutableStateOf(RoomChatThread(messages = turn(2) + turn(3)))
        rule.setContent { CentraidTheme(dark = false) { ChatTranscript(thread, env) } }
        rule.onNodeWithText("Answer 2").performTouchInput { longClick() }
        thread = RoomChatThread(messages = turn(1) + turn(2) + turn(3))
        rule.onNodeWithText("Answer 1").assertExists()
        rule.onNodeWithText("Try again").performClick()
        assertEquals(listOf("again2"), taps)
    }

    @Test
    fun aNewMessageDoesNotDrawTheOnesBeforeItAgain() {
        var looked = 0
        val paths = object : AbstractMap<String, String>() {
            override val entries = emptySet<Map.Entry<String, String>>()
            override fun get(key: String): String? = null.also { looked++ }
        }
        fun room(count: Int) = Room(
            kind = RoomKind.ROOM_KIND_CHAT, key = "chat",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(
                        chat_thread = RoomChatThread(
                            messages = List(count) { at ->
                                val face = RoomInitials(text = "RK", hue_key = "people", round = true, photo = "face").takeIf { at < 2 }
                                answer.copy(key = "a$at", reply = RoomChatReply(lead = line("Answer $at"), face = face))
                            },
                        ),
                    ),
                ),
            ),
        )
        var count by mutableStateOf(2)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalSearchPhotoPaths provides paths) {
                    val shown = count
                    RoomChatLayout(room(shown), onTap = { taps += "$shown $it" }, onChange = {})
                }
            }
        }
        rule.waitForIdle()
        val before = looked
        assertTrue(before >= 2)
        count = 3
        rule.onNodeWithText("Answer 2").assertExists()
        assertEquals(before, looked)
        val copies = rule.onNodeWithText("Answer 0").fetchSemanticsNode().config[SemanticsActions.CustomActions]
        rule.runOnUiThread { copies.first { it.label == "Copy" }.action() }
        assertEquals(listOf("3 copy"), taps)
    }

    @Test
    fun rightToLeftGoesBackToTheRightAndCountsAsWritten() {
        show(direction = LayoutDirection.Rtl) {
            RoomChatMessage(
                key = "q", mine = true, text = "Which year?",
                versions = RoomChatVersions(label = "1 / 3", earlier = action("before", "Earlier"), later = action("after", "Later")),
            )
        }
        assertTrue(bounds("before").left > bounds("after").left)
        val count = layoutOf("1 / 3")
        assertTrue(count.getBoundingBox(0).left < count.getBoundingBox(4).left)
        val asked = layoutOf("Which year?")
        assertTrue("the question mark ends the line", asked.getBoundingBox(9).left < asked.getBoundingBox(10).left)
    }

    @Test
    fun atTheLargestTextTheButtonsWrapAndKeepEveryWord() {
        val labels = listOf("Remind me tomorrow morning", "Directions to Café Lume", "Not the other Ravi Shah")
        show(fontScale = 2f) { answer.copy(reply = RoomChatReply(lead = line("Lunch with Ana is today."), buttons = labels.mapIndexed { at, it -> action("b$at", it) })) }
        labels.forEachIndexed { at, label ->
            val words = layoutOf(label)
            assertFalse(words.didOverflowHeight)
            for (line in 0 until words.lineCount) {
                assertFalse(words.isLineEllipsized(line))
                assertTrue(words.getLineRight(line) <= words.size.width + 1)
            }
            if (at > 0) assertTrue(bounds("b$at").top >= bounds("b${at - 1}").bottom)
        }
    }

    @Test
    fun theChosenButtonTurnsLightInTheDark() {
        var dark by mutableStateOf(false)
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = dark) {
                ink = appAccent("").fill
                ChatMessageView(answer.copy(reply = RoomChatReply(lead = line("₹6,870."), buttons = listOf(action("back", "Eating out", "X").copy(primary = true)))), env)
            }
        }
        rule.onNodeWithTag("back").assertTouchHeightIsEqualTo(48.dp)
        val inset = with(rule.density) { 8.dp.toPx() }
        fun face() = bounds("back").let { at -> rule.runOnIdle { view.drawToBitmap() }.getPixel((at.left + inset).toInt(), at.center.y.toInt()) }
        val light = face()
        assertEquals(ink.toArgb(), light)
        dark = true
        rule.waitForIdle()
        assertEquals(ink.toArgb(), face())
        assertTrue(face() != light)
    }
}
