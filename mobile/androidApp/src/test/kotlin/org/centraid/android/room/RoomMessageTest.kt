package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.dp
import centraid.core.v1.Room
import centraid.core.v1.RoomActionBar
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomBarKey
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomStatusLine
import centraid.core.v1.RoomTab
import centraid.core.v1.StatusKind
import org.centraid.design.CentraidGeometry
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
class RoomMessageTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val page = Room(
        key = "notes",
        kind = RoomKind.ROOM_KIND_APP_PLACE,
        header_ = RoomHeader(title = "Notes", subtitle = "30 notes"),
        band = RoomBand(
            home_selector_id = "home",
            search_selector_id = "search",
            more_selector_id = "more",
            tabs = listOf(RoomTab(selector_id = "tab/notes", label = "Notes", icon = "Notes", selected = true)),
        ),
        ready = RoomReady(blocks = List(30) { RoomBlock(row = RoomRow(selector_id = "note/$it", title = "Note $it")) }),
    )

    private fun top(tag: String) = rule.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot().top

    @Test
    fun neitherTheFloatingBarNorTheActionBarFadesThePage() {
        var room by mutableStateOf(page)
        rule.setContent { CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) } }
        rule.onNodeWithTag("room-glass-footer", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithTag("room-foot-fade", useUnmergedTree = true).assertDoesNotExist()

        room = page.copy(band = null, action_bar = RoomActionBar(keys = listOf(RoomBarKey(selector_id = "share", icon = "Share", label = "Share"))))
        rule.waitForIdle()
        rule.onNodeWithTag("room-foot-fade", useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun aMessageLiesOverThePageAboveTheBarAndMovesNeither() {
        var room by mutableStateOf(page)
        var notice by mutableStateOf<RoomStatusLine?>(null)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalNotice provides notice) { RoomView(room = room, onTap = {}, onChange = {}) }
            }
        }
        repeat(8) { rule.onNodeWithTag("room-scroll-content").performTouchInput { swipeUp() } }
        val row = top("note/29")
        val bar = top("room-glass-footer")
        assertTrue("the last row rests clear of the bar", rule.onNodeWithTag("note/29", useUnmergedTree = true).getUnclippedBoundsInRoot().bottom <= bar)

        room = page.copy(status_line = RoomStatusLine(sentence = "Note added", action_label = "Undo", action_selector_id = "undo"))
        rule.onNodeWithTag("room-status-line").assertIsDisplayed()
        val message = rule.onNodeWithTag("room-status-line").getUnclippedBoundsInRoot()
        assertTrue("above the bar and next to it", message.bottom <= bar && message.bottom >= bar - 24.dp)
        assertEquals(row, top("note/29"))
        assertEquals(bar, top("room-glass-footer"))

        room = page
        notice = RoomStatusLine(sentence = "Couldn’t do that. Try again.")
        rule.onNodeWithTag("room-status-line").assertIsDisplayed()
        assertEquals(row, top("note/29"))
        assertEquals(bar, top("room-glass-footer"))
    }

    @Test
    fun aNativeNoticeCanBeDismissedWithoutTappingThePageUnderIt() {
        var notice by mutableStateOf(RoomStatusLine(sentence = "Couldn’t file this item, so it’s still in Share-in.", seq = 1))
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalNotice provides notice) {
                    RoomView(room = page, onTap = { taps.add(it) }, onChange = {})
                }
            }
        }
        val line = rule.onNodeWithTag("room-status-line")
        line.assertIsDisplayed()
        rule.onNodeWithText("Dismiss").assertIsDisplayed().performClick()
        line.assertDoesNotExist()
        assertTrue(taps.isEmpty())
        notice = notice.copy(seq = 2)
        line.assertIsDisplayed()
        line.performTouchInput { swipe(center, center + Offset(0f, 200f)) }
        line.assertDoesNotExist()
        assertTrue(taps.isEmpty())
    }

    @Test
    fun undoSitsEvenlyInAPillNoTallerThanItsRow() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    room = page.copy(status_line = RoomStatusLine(sentence = "Reminder added", action_label = "Undo", action_selector_id = "undo")),
                    onTap = {},
                    onChange = {},
                )
            }
        }
        val pill = rule.onNodeWithTag("room-status-line").getUnclippedBoundsInRoot()
        val verb = rule.onNodeWithTag("undo-pill", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(44f, (pill.bottom - pill.top).value, 0.5f)
        assertEquals(6f, (verb.top - pill.top).value, 0.5f)
        assertEquals(6f, (pill.bottom - verb.bottom).value, 0.5f)
    }

    @Test
    fun aLongMessageStaysAboveTheBarOnHomeToo() {
        var sentence by mutableStateOf("Reminder added")
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    room = page.copy(
                        kind = RoomKind.ROOM_KIND_HOME,
                        status_line = RoomStatusLine(sentence = sentence, action_label = "Undo", action_selector_id = "undo"),
                    ),
                    onTap = {},
                    onChange = {},
                )
            }
        }
        val short = rule.onNodeWithTag("room-status-line").getUnclippedBoundsInRoot()
        sentence = "Couldn’t add the reminder. Your words are still in the box, so try again in a moment."
        val long = rule.onNodeWithTag("room-status-line").getUnclippedBoundsInRoot()
        val bar = top("room-glass-footer")
        assertTrue("it takes more lines", long.bottom - long.top > short.bottom - short.top + 8.dp)
        assertTrue("and still ends above the bar", long.bottom <= bar && long.bottom >= bar - 24.dp)
    }

    @Test
    fun aMessageOnAPageWithoutABarStandsAtTheFoot() {
        val pushed = page.copy(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, band = null)
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    room = pushed.copy(status_line = RoomStatusLine(sentence = "Done", action_label = "Undo", action_selector_id = "undo")),
                    onTap = {},
                    onChange = {},
                )
            }
        }
        val foot = rule.onNodeWithTag("room-scroll-content").getUnclippedBoundsInRoot().bottom
        val message = rule.onNodeWithTag("room-status-line").getUnclippedBoundsInRoot()
        assertTrue(message.bottom <= foot && message.bottom >= foot - 48.dp)
    }

    @Test
    fun aMessageThatWentStaysGoneWhenAPageOverItsRoomClosesAndANewOneShows() {
        var covered by mutableStateOf(false)
        var status by mutableStateOf(RoomStatusLine(sentence = "Note added", kind = StatusKind.STATUS_KIND_DONE, seq = 1))
        rule.setContent {
            val places = rememberSaveableStateHolder()
            CentraidTheme(dark = false) {
                if (!covered) {
                    places.SaveableStateProvider("rooms") {
                        RoomView(room = page.copy(status_line = status), onTap = {}, onChange = {})
                    }
                }
            }
        }
        val message = rule.onNodeWithTag("room-status-line")
        fun coverAndReturn() {
            covered = true
            rule.waitForIdle()
            covered = false
            rule.waitForIdle()
        }

        message.assertIsDisplayed()
        rule.mainClock.advanceTimeBy(CentraidGeometry.STATUS_FADE_SECONDS * 1000L + 1000L)
        message.assertDoesNotExist()
        coverAndReturn()
        message.assertDoesNotExist()

        status = RoomStatusLine(sentence = "Couldn’t add the note.", refused = true, seq = 2)
        message.assertIsDisplayed()
        coverAndReturn()
        message.assertIsDisplayed()
        message.performTouchInput { swipe(center, center + Offset(0f, 200f)) }
        message.assertDoesNotExist()
        coverAndReturn()
        message.assertDoesNotExist()
    }

    @Test
    fun aMessageInASheetLeavesEveryRowInSight() {
        var status by mutableStateOf<RoomStatusLine?>(null)
        val sheet = page.copy(
            kind = RoomKind.ROOM_KIND_SHEET,
            band = null,
            ready = RoomReady(blocks = List(5) { RoomBlock(row = RoomRow(selector_id = "note/$it", title = "Note $it")) }),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomSheetBody(room = sheet.copy(status_line = status), onTap = {}, onChange = {}) }
        }
        status = RoomStatusLine(sentence = "Couldn’t add the attachment. Choose it again.", refused = true)
        val message = rule.onNodeWithTag("room-status-line").assertIsDisplayed().getUnclippedBoundsInRoot()
        val last = rule.onNodeWithTag("note/4", useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("the last row ends above the message", last.bottom <= message.top)
        assertTrue("and next to it", message.top - last.bottom <= 32.dp)
    }
}
