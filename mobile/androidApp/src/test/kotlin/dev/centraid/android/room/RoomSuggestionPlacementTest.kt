package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomField
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomText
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
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomSuggestionPlacementTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val suggest = RoomNoteMentionSuggest(
        candidates = listOf(RoomNoteMentionCandidate(selector_id = "pick/road", title = "#road-trip")),
    )

    private fun field(id: String) = RoomField(
        selector_id = id,
        hint = "Add a tag",
        text = RoomText(value_ = "ro", suggest = suggest),
    )

    private fun bounds(tag: String) = rule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    @Test
    fun aFormFieldsSuggestionsStandInFlowDirectlyUnderTheField() {
        rule.setContent {
            CentraidTheme(dark = false) { RoomFieldView(field("field/where"), onTap = {}, onChange = {}) }
        }
        val input = bounds("field/where-input")
        val list = bounds("field/where-suggest-list")
        assertTrue(list.top >= input.bottom)
        assertTrue(list.top - input.bottom < 48f * 3)
    }

    @Test
    fun aTagFieldSitsAfterTheLastChipAndItsSuggestionsStandUnderTheRow() {
        val tags = RoomTags(
            selector_id = "tags",
            chips = listOf(RoomChip(label = "#travel"), RoomChip(label = "#lisbon")),
            input = field("tags/input"),
            close_selector_id = "tags/close",
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomTagsBlock(tags, onTap = {}, onChange = {}) }
        }
        val input = bounds("tag-field-input")
        val list = bounds("tags/input-suggest-list")
        assertTrue(input.left > bounds("tags").left)
        assertTrue(list.top >= input.bottom)
        assertTrue(list.top - input.bottom < 48f * 3)
        assertEquals(168f * 2, input.width, 1f)
    }
}
