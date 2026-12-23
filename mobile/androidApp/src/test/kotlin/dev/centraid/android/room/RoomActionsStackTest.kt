package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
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
@Config(qualifiers = "w360dp-h740dp-xhdpi", sdk = [34])
class RoomActionsStackTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun bounds() = run {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomActionsBlock(
                    pills = RoomActions(
                        actions = listOf(
                            RoomAction(selector_id = "move", label = "Move all to today", enabled = true),
                            RoomAction(selector_id = "complete", label = "Complete all", enabled = true),
                        ),
                    ),
                    onTap = {},
                )
            }
        }
        listOf("move", "complete").map { rule.onNodeWithTag(it).getUnclippedBoundsInRoot() }
    }

    @Test
    fun twoActionsStandSideBySide() {
        val (move, complete) = bounds()
        assertEquals(move.top, complete.top)
    }

    @Test
    @Config(fontScale = 2f)
    fun theLargestTextGivesEachActionItsOwnLine() {
        val (move, complete) = bounds()
        assertTrue(complete.top >= move.bottom)
    }
}
