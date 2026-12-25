package org.centraid.android.kit

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w320dp-h891dp-xhdpi", sdk = [34])
class RowMetaWidthTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun bounds(text: String) =
        rule.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot

    @Test
    fun trailingWordsStandOnTheTitleLineAndTheMetaRunsUnderThem() {
        val meta = "Edited 12 Nov in the Lisbon trip notebook"
        rule.setContent {
            CentraidTheme(dark = false) { CentraidRow(title = "Ada", meta = meta, trailing = "1 of 3 done") }
        }
        val title = bounds("Ada")
        val tally = bounds("1 of 3 done")
        val line = bounds(meta)
        assertTrue("the tally is beside the title: $tally, $title", tally.top < title.bottom)
        assertTrue("the meta line runs under the tally: $line, $tally", line.right > tally.left && line.top >= tally.bottom)
    }
}
