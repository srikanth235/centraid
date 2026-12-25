package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomSelection
import org.centraid.android.kit.KitGeometry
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
class SelectingTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val taps = mutableListOf<String>()

    private fun bar(enabled: Boolean) = rule.setContent {
        CentraidTheme(dark = false) {
            RoomSelectionSlot(
                RoomSelection(
                    on = true,
                    done_selector_id = "selection/done",
                    actions = listOf(
                        RoomMenuItem(selector_id = "tag", label = "Tag", icon = "Tag", enabled = enabled),
                        RoomMenuItem(selector_id = "trash", label = "Move to trash", icon = "Trash", enabled = enabled, destructive = true),
                    ),
                ),
                onTap = { taps += it },
            )
        }
    }

    @Test
    fun theBarKeepsItsKeysGreyUntilSomethingIsPicked() {
        bar(enabled = false)
        rule.onNodeWithTag("tag").assertIsNotEnabled()
        rule.onNodeWithTag("trash").assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), taps)
    }

    @Test
    fun aPickedItemTurnsTheKeysOn() {
        bar(enabled = true)
        rule.onNodeWithTag("trash").assertIsEnabled().performClick()
        assertEquals(listOf("trash"), taps)
    }

    @Test
    fun doneEndsAtTheRightEdgeOfThePage() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomHeaderSlot(
                    kind = RoomKind.ROOM_KIND_APP_PLACE,
                    header = RoomHeader(
                        title = "Select items",
                        keys = listOf(
                            RoomKey(selector_id = "selection/more", role = RoomKeyRole.ROOM_KEY_ROLE_TOOL, icon = "MoreHoriz", label = "More", enabled = true),
                            RoomKey(selector_id = "selection/done", role = RoomKeyRole.ROOM_KEY_ROLE_WORD, label = "Done", enabled = true),
                        ),
                    ),
                    onTap = { taps += it },
                )
            }
        }
        val done = rule.onNodeWithTag("selection/done", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val more = rule.onNodeWithTag("selection/more", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals((411.dp - KitGeometry.GUTTER).value, done.right.value, 1f)
        assertTrue(done.left - more.right in 0.dp..12.dp)
    }
}
