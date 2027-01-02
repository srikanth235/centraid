package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomField
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomText
import org.centraid.android.kit.Surface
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
    fun aCompactRemoveButtonKeepsItsTouchAreaWithoutTakingTheLabelOrItsNeighbour() =
        checkCompactTags(LayoutDirection.Ltr)

    @Test
    fun compactTagsMirrorTheGlyphAndKeepAdjacentTouchesSeparate() =
        checkCompactTags(LayoutDirection.Rtl)

    private fun checkCompactTags(direction: LayoutDirection) {
        val labels = listOf("#A", "#B", "#Training day", "#" + "W".repeat(60))
        val tags = RoomTags(
            selector_id = "tags",
            chips = labels.mapIndexed { index, label ->
                RoomChip(label = label, selector_id = "open/$index", remove_selector_id = "remove/$index")
            },
        )
        val tapped = mutableListOf<String>()
        lateinit var view: View
        var ink = 0
        rule.setContent {
            CentraidTheme(dark = false) {
                view = LocalView.current
                ink = Surface.meta.toArgb()
                CompositionLocalProvider(LocalLayoutDirection provides direction) {
                    RoomTagsBlock(tags, onTap = { tapped.add(it) }, onChange = {})
                }
            }
        }
        val image = rule.runOnIdle { view.drawToBitmap() }
        val target = with(rule.density) { 48.dp.toPx() }
        val slot = with(rule.density) { 24.dp.toPx() }
        val rtl = direction == LayoutDirection.Rtl
        assertTrue(bounds("open/3").top > bounds("open/0").top)
        for (index in labels.indices) {
            val label = rule.onNodeWithTag("open/$index")
            val remove = rule.onNodeWithTag("remove/$index")
            val open = label.fetchSemanticsNode().touchBoundsInRoot
            val area = remove.fetchSemanticsNode().touchBoundsInRoot
            assertTrue(open.width >= target && open.height >= target)
            assertEquals(target, area.width, 1f)
            assertEquals(target, area.height, 1f)
            assertTrue(if (rtl) area.right <= open.left else area.left >= open.right)
            assertTrue(area.left >= bounds("tags").left && area.right <= bounds("tags").right)

            // Measure the painted X independently of the full clickable rectangle.
            val columns = (area.left.toInt() until area.right.toInt()).filter { x ->
                image.getPixel(x, area.center.y.toInt()) == ink
            }
            assertTrue("visible remove glyph for ${labels[index]}", columns.isNotEmpty())
            val glyph = (columns.first() + columns.last() + 1) / 2f
            val boundary = if (rtl) area.right else area.left
            assertEquals(if (rtl) boundary - slot / 2 else boundary + slot / 2, glyph, 1f)
            val word = rule.onNodeWithText(labels[index], useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
            assertEquals(boundary, if (rtl) word.left else word.right, 1f)
            for (node in listOf(label, remove)) {
                node.performTouchInput { click(Offset(1f, centerY)) }
                node.performTouchInput { click(Offset(right - 1f, centerY)) }
            }
            remove.performTouchInput { click(Offset(glyph - area.left, centerY)) }
        }
        assertEquals(labels.indices.flatMap { listOf("open/$it", "open/$it", "remove/$it", "remove/$it", "remove/$it") }, tapped)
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
