package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomPlace
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import dev.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomRestoreAnchorTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun returningRoomRestoresTheCoreProvidedScrollAnchor() {
        val blocks = (0 until 40).map { index ->
            RoomBlock(row = RoomRow(selector_id = "row/$index", title = "Row $index"))
        }
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "people/detail",
            header_ = RoomHeader(title = "Person", back = RoomBack(label = "People", selector_id = "back")),
            restore = RoomPlace(anchor_selector_id = "row/39"),
            ready = RoomReady(blocks = blocks),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) }
        }
        rule.waitForIdle()

        rule.onNodeWithTag("row/39").assertIsDisplayed()
    }
}
