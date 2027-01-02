package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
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

    private fun checkRoundActions(width: Int) {
        val groups = listOf(
            listOf("Log interaction"),
            listOf("Mail", "Log interaction"),
            listOf("Message", "Call", "Log interaction"),
            listOf("Message", "Call", "Mail", "Log interaction"),
            listOf("Move earlier", "Move later"),
        )
        val tapped = mutableListOf<String>()
        var scale = 1f
        rule.setContent {
            CentraidTheme(dark = false) {
                scale = LocalDensity.current.fontScale
                Column(Modifier.width(width.dp)) {
                    groups.forEachIndexed { group, labels ->
                        val keys = labels.mapIndexed { index, label ->
                            RoomAction(selector_id = "action/$group/$index", label = label, enabled = label != "Move earlier")
                        }
                        RoomActionsBlock(RoomActions(round = true, actions = keys), onTap = { tapped.add(it) })
                    }
                }
            }
        }
        rule.waitForIdle()
        groups.forEachIndexed { group, labels ->
            val cells = labels.indices.map { rule.onNodeWithTag("action/$group/$it").getUnclippedBoundsInRoot() }
            val paddingLeft = cells.first().left.value
            val paddingRight = width - cells.last().right.value
            assertEquals("center $labels", paddingLeft, paddingRight, 0.6f)
            cells.forEach { cell ->
                assertTrue("$labels", cell.width.value in 52f..(84f * scale.coerceIn(1f, 1.3f) + 0.6f))
            }
            cells.zipWithNext { a, b ->
                assertEquals(a.top, b.top)
                assertEquals(8f, (b.left - a.right).value, 0.6f)
            }
        }
        rule.onNodeWithTag("action/4/0").assertIsNotEnabled()
        rule.onNodeWithTag("action/1/0").performClick()
        rule.onNodeWithTag("action/1/1").performClick()
        assertEquals(listOf("action/1/0", "action/1/1"), tapped)
    }

    @Test
    fun shortContactAndRuleActionRowsStayTogetherInTheMiddle() = checkRoundActions(360)

    @Test
    @Config(fontScale = 2f)
    fun roundActionsFitANarrowPhoneAtLargeText() = checkRoundActions(320)

    @Test
    @Config(fontScale = 2f)
    fun theLargestTextGivesEachActionItsOwnLine() {
        val (move, complete) = bounds()
        assertTrue(complete.top >= move.bottom)
    }
}
