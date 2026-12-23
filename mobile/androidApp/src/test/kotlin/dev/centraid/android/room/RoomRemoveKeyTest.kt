package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomRemoveKeyTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun aLinkedRowDrawsItsRemoveKeyAndTapsItsOwnSelector() {
        assertKeyTaps(
            "linked/n1/remove",
            RoomRow(
                selector_id = "linked/n1",
                title = "Packing list",
                remove_selector_id = "linked/n1/remove",
                remove_label = "Remove link to Packing list",
            ),
        )
    }

    @Test
    fun aRowAroundAnItemDrawsItsLinkKeyAndTapsItsOwnSelector() {
        assertKeyTaps(
            "around/n1/link",
            RoomRow(
                selector_id = "around/n1",
                title = "Packing list",
                link_selector_id = "around/n1/link",
                link_label = "Link Packing list",
            ),
        )
    }

    private fun assertKeyTaps(selector: String, row: RoomRow) {
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "links/example",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(row = row),
                ),
            ),
        )
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = taps::add, onChange = {})
            }
        }

        rule.onNodeWithTag(selector).assertHasClickAction().performClick()
        assertEquals(listOf(selector), taps)
    }
}
