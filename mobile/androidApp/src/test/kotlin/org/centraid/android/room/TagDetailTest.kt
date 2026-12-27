package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomTags
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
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
}
