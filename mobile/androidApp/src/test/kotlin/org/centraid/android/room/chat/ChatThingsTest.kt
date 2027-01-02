package org.centraid.android.room.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChatFace
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatPhotos
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomCheckState
import centraid.core.v1.RoomInitials
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomThumb
import org.centraid.android.room.LocalRoomPhotoContentResolver
import org.centraid.android.room.RoomPhotoContentResolver
import org.centraid.android.room.RoomView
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
class ChatThingsTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private val env = ChatEnv(taps::add, {}, ChatReader(), false)

    private fun action(id: String, label: String, icon: String = "") = RoomAction(selector_id = id, label = label, icon = icon, enabled = true)

    private fun show(reply: RoomChatReply, direction: LayoutDirection = LayoutDirection.Ltr, fontScale: Float = 1f) {
        val lead = RoomRichLine(spans = listOf(RoomRichSpan(text = "Here.")))
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(
                    LocalLayoutDirection provides direction,
                    LocalDensity provides Density(LocalDensity.current.density, fontScale),
                ) { ChatMessageView(RoomChatMessage(key = "a", text = "Here.", reply = reply.copy(lead = lead)), env) }
            }
        }
    }

    private fun tap(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().performClick()

    private fun bounds(tag: String): Rect = rule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    private fun dp(value: Int): Float = with(rule.density) { value.dp.toPx() }

    private fun item(id: String, title: String, state: RoomCheckState, trailing: String = "") = RoomRow(
        selector_id = "open/$id", title = title, trailing = trailing,
        mark = RoomMark(check = RoomCheck(state = state, selector_id = "tick/$id", hue_key = "reminders")),
    )

    @Test
    fun theLiveRowsTickOpenAndTakeOneMoreInOneCard() {
        show(
            RoomChatReply(
                rows = listOf(
                    item("spinach", "Spinach", RoomCheckState.ROOM_CHECK_STATE_OFF, "18:00"),
                    item("bananas", "Bananas", RoomCheckState.ROOM_CHECK_STATE_ON, "Just now"),
                ),
                more = action("more", "Show more"),
                add = action("add", "Add something", "Plus"),
            ),
        )
        rule.onNodeWithTag("tick/spinach").assertIsOff().assertContentDescriptionEquals("Spinach")
        rule.onNodeWithTag("tick/bananas").assertIsOn()
        rule.onAllNodesWithTag("chat-rows").fetchSemanticsNodes().single()
        listOf("tick/spinach", "open/spinach", "tick/bananas", "more", "add").forEach { tap(it) }
        assertEquals(listOf("tick/spinach", "open/spinach", "tick/bananas", "more", "add"), taps)
        assertTrue(bounds("open/bananas").bottom <= bounds("more").top && bounds("more").bottom <= bounds("add").top)
        assertEquals(bounds("chat-rows").bottom, bounds("add").bottom)
    }

    @Test
    fun aListWithNothingLeftStillTakesSomething() {
        show(RoomChatReply(add = action("add", "Add something", "Plus")))
        rule.onNodeWithTag("add").assertTextEquals("Add something")
        assertEquals(bounds("chat-rows"), bounds("add"))
        tap("add")
        assertEquals(listOf("add"), taps)
    }

    private fun photos(count: Int, more: RoomAction? = null) = RoomChatReply(
        photos = RoomChatPhotos(tiles = List(count) { RoomPhotoTile(selector_id = "photo/$it", thumb = RoomThumb(ref = "blob-$it"), a11y_label = "Beach, photo $it") }, more = more),
    )

    @Test
    fun theFirstPhotoIsLargeAndTheRestStandOnItsGrid() {
        show(photos(6, action("album", "18 more")))
        val whole = bounds("chat-photos")
        val tiles = List(6) { bounds("photo/$it") }
        assertEquals(dp(239), tiles[0].height, 0f)
        assertEquals(tiles[4].right, tiles[0].right, 1f)
        assertEquals(tiles[5].left, tiles[1].left, 1f)
        assertEquals(tiles[0].bottom, tiles[2].bottom, 0f)
        assertEquals(whole.right, tiles[5].right, 1f)
        assertEquals(whole.bottom, tiles[5].bottom, 0f)
        rule.onNodeWithTag("photo/3").assertContentDescriptionEquals("Beach, photo 3")
        rule.onNodeWithTag("album").assertTextEquals("18 more")
        assertTrue(bounds("album").height >= dp(48) && bounds("album").right == tiles[5].right)
        tap("photo/0")
        tap("album")
        rule.onNodeWithTag("photo/5").performTouchInput { click(topLeft) }
        assertEquals(listOf("photo/0", "album", "photo/5"), taps)
    }

    @Test
    fun aFewPhotosLeaveNoHole() {
        show(photos(4))
        val whole = bounds("chat-photos")
        assertEquals(whole.left, bounds("photo/3").left, 0f)
        assertEquals(whole.right, bounds("photo/3").right, 0f)
    }

    @Test
    fun onePhotoTakesTheWholeWidth() {
        show(photos(1))
        assertEquals(bounds("chat-photos"), bounds("photo/0"))
    }

    @Test
    fun rightToLeftStartsThePhotosAtTheRight() {
        show(photos(6), direction = LayoutDirection.Rtl)
        assertEquals(bounds("chat-photos").right, bounds("photo/0").right, 0f)
        assertTrue(bounds("photo/5").left < bounds("photo/3").left)
    }

    @Test
    fun thePhotosOfAChatAreLookedUpTogether() {
        val asked = mutableListOf<List<String>>()
        val resolver = RoomPhotoContentResolver("vault") { refs -> asked += refs; emptyMap() }
        val messages = listOf(RoomChatMessage(key = "a", reply = photos(2)), RoomChatMessage(key = "b", reply = photos(3)))
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    RoomView(
                        Room(kind = RoomKind.ROOM_KIND_CHAT, key = "chat", ready = RoomReady(blocks = listOf(RoomBlock(chat_thread = RoomChatThread(messages = messages))))),
                        onTap = taps::add, onChange = {},
                    )
                }
            }
        }
        rule.waitForIdle()
        assertEquals(listOf(listOf("blob-0", "blob-1", "blob-2")), asked)
    }

    private val ravis = RoomChatReply(
        faces = listOf("Ravi Kumar" to "Colleague", "Ravi Shah" to "Cousin").map { (name, detail) ->
            RoomChatFace(selector_id = "pick/$detail", initials = RoomInitials(text = "R", hue_key = "people", round = true), name = name, detail = detail)
        },
    )

    @Test
    fun whichOneIsAskedWithTheirFacesSideBySide() {
        show(ravis)
        rule.onNodeWithTag("pick/Colleague").assertTextEquals("Ravi Kumar", "Colleague")
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button))
        assertEquals(bounds("pick/Colleague").top, bounds("pick/Cousin").top)
        assertEquals(bounds("pick/Colleague").width, bounds("pick/Cousin").width, 1f)
        tap("pick/Cousin")
        assertEquals(listOf("pick/Cousin"), taps)
    }

    @Test
    fun atTheLargestTextTheFacesStandUnderEachOther() {
        show(ravis, fontScale = 2f)
        assertTrue(bounds("pick/Colleague").bottom <= bounds("pick/Cousin").top)
        assertEquals(bounds("chat-faces").width, bounds("pick/Cousin").width, 0f)
    }
}
