package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomTags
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
@Config(qualifiers = "en-rUS-w411dp-h891dp-xhdpi", sdk = [34])
class TagDetailTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun aShortTagHasSeparateOpenRemoveAndAddTargets() {
        val requests = mutableListOf<String>()
        val tags = RoomTags(
            selector_id = "tags",
            chips = listOf(RoomChip(label = "#a", selector_id = "open", remove_selector_id = "remove")),
            add = RoomAction(label = "Add tag", selector_id = "add", enabled = true),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomTagsBlock(tags = tags, onTap = requests::add, onChange = {})
            }
        }
        val actions = listOf("open", "remove", "add")
        for (key in actions) {
            rule.onNodeWithTag(key).assertHeightIsAtLeast(48.dp).assertWidthIsAtLeast(48.dp).performClick()
        }
        assertEquals(actions, requests)
    }

    @Test
    fun thePillAndAddAreCompactInsideTheFullTouchTargets() {
        lateinit var view: View
        val tags = RoomTags(
            selector_id = "tags",
            chips = listOf(RoomChip(label = "#travel", selector_id = "open", remove_selector_id = "remove")),
            add = RoomAction(label = "Add a tag", selector_id = "add", enabled = true),
        )
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                RoomTagsBlock(tags, onTap = {}, onChange = {}, modifier = Modifier.background(Color.Green))
            }
        }
        val image = rule.runOnIdle { view.drawToBitmap() }
        fun bounds(key: String) = rule.onNodeWithTag(key).fetchSemanticsNode().boundsInRoot
        val open = bounds("open")
        val remove = bounds("remove")
        val add = bounds("add")
        assertEquals(remove.right, add.left, 1f)
        val inset = with(rule.density) { 12.dp.toPx() }
        val label = rule.onNodeWithText("#travel", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertEquals(inset, label.left - open.left, 1f)
        val last = (remove.left.toInt() until remove.right.toInt()).last { x ->
            image.getPixel(x, remove.center.y.toInt()) != Color.Green.toArgb()
        }
        assertEquals(inset, remove.right - last - 1, 1f)
        for (area in listOf(open, add)) {
            val painted = (area.top.toInt() until area.bottom.toInt()).filter { y ->
                (area.left.toInt() until area.right.toInt()).any { x -> image.getPixel(x, y) != Color.Green.toArgb() }
            }
            assertEquals(with(rule.density) { 32.dp.toPx() }, painted.last() - painted.first() + 1f, 2f)
        }
    }

    @Test
    @Config(fontScale = 2f)
    fun thePillAndAddGrowForLargerText() {
        val tags = RoomTags(
            selector_id = "tags",
            chips = listOf(RoomChip(label = "#travel", selector_id = "open", remove_selector_id = "remove")),
            add = RoomAction(label = "Add a tag", selector_id = "add", enabled = true),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomTagsBlock(tags, onTap = {}, onChange = {}) }
        }
        for ((key, label) in listOf("open" to "#travel", "add" to "Add a tag")) {
            val area = rule.onNodeWithTag(key).fetchSemanticsNode().boundsInRoot
            val text = rule.onNodeWithText(label, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
            val margin = with(rule.density) { 12.dp.toPx() }
            assertTrue(text.top >= area.top + margin && text.bottom <= area.bottom - margin)
        }
    }
}
