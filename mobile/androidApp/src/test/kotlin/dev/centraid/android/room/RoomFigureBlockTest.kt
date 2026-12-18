package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Density
import centraid.core.v1.RoomFigure
import centraid.core.v1.RoomFigurePart
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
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
class RoomFigureBlockTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun draw(fontScale: Float) {
        val figure = RoomFigure(
            value_ = "-₹1,840 Money out",
            value_parts = listOf(RoomFigurePart(text = "-₹1,840"), RoomFigurePart(text = "Money out", unit = true)),
            mono = true,
            bare = true,
        )
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
                CentraidTheme(dark = false) { RoomFigureBlock(figure, onTap = {}) }
            }
        }
    }

    private fun check(scale: Float) {
        draw(scale)
        val block = rule.onNodeWithTag("block-figure").fetchSemanticsNode().boundsInRoot
        val amount = rule.onNodeWithText("-₹1,840", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val caption = rule.onNodeWithText("Money out", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertTrue("amount in block at $scale", amount.right <= block.right && amount.bottom <= block.bottom)
        assertTrue("caption in block at $scale: $caption vs $block", caption.right <= block.right && caption.bottom <= block.bottom + 1f)
    }

    @Test
    fun amountIsOneRunAndItsCaptionStaysInsideAtDefaultText() = check(1f)

    @Test
    fun amountIsOneRunAndItsCaptionStaysInsideAtTheLargestText() = check(2f)

    @Test
    fun anAmountKeepsItsDigitsEvenWithoutAMonospaceFace() {
        draw(1f)
        val node = rule.onNodeWithText("-₹1,840", useUnmergedTree = true).fetchSemanticsNode()
        val results = mutableListOf<TextLayoutResult>()
        node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(results)
        val style = results.single().layoutInput.style
        assertNotEquals(FontFamily.Monospace, style.fontFamily)
        assertEquals("tnum", style.fontFeatureSettings)
    }
}
