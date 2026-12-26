package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomField
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomText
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
    fun aCompactRemoveButtonKeepsItsTouchAreaWithoutTakingTheLabelOrItsNeighbour() {
        val labels = listOf("#A", "#B", "#Training day", "#" + "W".repeat(60))
        val tags = RoomTags(
            selector_id = "tags",
            chips = labels.mapIndexed { index, label ->
                RoomChip(label = label, selector_id = "open/$index", remove_selector_id = "remove/$index")
            },
        )
        val tapped = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) { RoomTagsBlock(tags, onTap = { tapped.add(it) }, onChange = {}) }
        }
        assertTrue(bounds("open/3").top > bounds("open/0").top)
        for (index in labels.indices) {
            val label = rule.onNodeWithTag("open/$index")
            val remove = rule.onNodeWithTag("remove/$index")
            val area = remove.fetchSemanticsNode().touchBoundsInRoot
            assertTrue(area.width >= 48f * 2 && area.height >= 48f * 2)
            val glyph = bounds("remove/$index")
            assertEquals(24f * 2, glyph.width, 1f)
            assertTrue(glyph.left >= bounds("open/$index").right)
            assertTrue(glyph.right <= bounds("tags").right)
            label.performTouchInput { click(center) }
            remove.performTouchInput { click(center) }
        }
        assertEquals(labels.indices.flatMap { listOf("open/$it", "remove/$it") }, tapped)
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
