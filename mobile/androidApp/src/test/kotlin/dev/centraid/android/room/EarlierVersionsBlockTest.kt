package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomEarlierVersions
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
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
class EarlierVersionsBlockTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun earlierVersionsSummaryIsAnAccessibleActionWithItsRustSelector() {
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "notes/note/example",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(earlier_versions = RoomEarlierVersions(
                        summary = "Earlier versions",
                        count = 2,
                        selector_id = "versions/open",
                    )),
                ),
            ),
        )
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = taps::add, onChange = {})
            }
        }

        rule.onNodeWithTag("versions/open")
            .assertHasClickAction()
            .assertTextContains("Earlier versions")
            .assertTextContains("2")
            .performClick()

        assertEquals(listOf("versions/open"), taps)
    }
}
