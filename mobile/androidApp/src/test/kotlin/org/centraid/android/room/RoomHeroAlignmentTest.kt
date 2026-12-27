package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomField
import centraid.core.v1.RoomHero
import centraid.core.v1.RoomInlineText
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomText
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "en-rUS-w411dp-h891dp-xhdpi", sdk = [34])
class RoomHeroAlignmentTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun circleAndStarStayAlignedWhenOpeningAShortTitle() = checkAlignment("Parcel", 1f)

    @Test
    fun circleAndStarStayOnTheFirstLineAtLargeText() =
        checkAlignment("Collect a parcel from the store", 2f)

    private fun checkAlignment(title: String, scale: Float) {
        fun edit(id: String, value: String) = RoomInlineText(
            field_ = RoomField(selector_id = id, label = id, text = RoomText(value_ = value)),
        )
        val hero = RoomHero(
            leading = true,
            title = title,
            title_edit = edit("title", title),
            body_edit = edit("notes", "Take the receipt"),
            mark = RoomMark(check = RoomCheck(selector_id = "complete")),
            starred = "Starred",
        )
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, scale)) {
                CentraidTheme(dark = false) {
                    RoomHeroBlock(hero, onTap = {}, onChange = {})
                }
            }
        }
        fun mark() = rule.onNodeWithTag("complete").fetchSemanticsNode().boundsInRoot.center
        fun star() = rule.onNodeWithContentDescription("Starred").fetchSemanticsNode().boundsInRoot.center
        val before = mark()
        val status = star()
        assertEquals(before.y, status.y, 1f)
        if (scale == 1f) {
            val words = rule.onNodeWithText(title, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
            assertEquals(words.center.y, before.y, 1f)
        }
        rule.onNodeWithTag("title").performClick()
        val editor = rule.onNodeWithTag("title-input").fetchSemanticsNode().boundsInRoot
        assertEquals(editor.center.y, mark().y, 2f)
        assertEquals(before, mark())
        assertEquals(status, star())
    }
}
