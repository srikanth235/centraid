package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomMade
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
class RoomMadeBlockTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var made by mutableStateOf(RoomMade())
    private var width by mutableStateOf(390.dp)

    private fun show() {
        rule.setContent {
            CentraidTheme(dark = false) { RoomMadeBlock(made, onTap = {}, modifier = Modifier.width(width)) }
        }
    }

    private fun layout(): TextLayoutResult {
        val results = mutableListOf<TextLayoutResult>()
        rule.onNodeWithTag("made/value").performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(results) }
        return results.single()
    }

    private fun checkWords(fontScale: Float) {
        show()
        val words = listOf("elevator", "jawline", "calm", "erasure", "copper", "ride", "maple", "oak")
        for (size in listOf(390.dp, 320.dp)) {
            for (separator in listOf("-", " ", ".", ",", "_", "")) {
                val join = if (separator == " ") separator else "$separator\u200B"
                for (count in 3..8) {
                    val parts = words.take(count) + "5"
                    rule.runOnIdle {
                        width = size
                        made = RoomMade(text = parts.joinToString(join))
                    }
                    val result = layout()
                    val case = "width $size, separator '$separator', count $count"
                    assertEquals(fontScale, result.layoutInput.density.fontScale, 0f)
                    assertFalse("overflow at $case", result.hasVisualOverflow)
                    assertEquals(case, parts.joinToString(separator), result.layoutInput.text.text)
                    val ends = parts.dropLast(1).runningFold(0) { end, word -> end + word.length + separator.length }
                    for (line in 0 until result.lineCount - 1) {
                        val end = result.getLineEnd(line)
                        assertTrue("break at $end, $case", end in ends)
                    }
                }
            }
        }
    }

    @Test
    fun wordsWrapAtTheirSeparators() = checkWords(1f)

    @Test
    @Config(fontScale = 2f)
    fun wordsWrapAtTheirSeparatorsAtTheLargestText() = checkWords(2f)

    @Test
    fun thePhraseIsOneUnalteredValueForTheScreenReader() {
        made = RoomMade(text = "elevator-\u200Bjawline-\u200Bcalm-\u200Berasure-\u200B5")
        show()
        rule.onNodeWithTag("made/value").assertTextEquals("elevator-jawline-calm-erasure-5")
        assertEquals(2, layout().lineCount)
    }

    @Test
    fun aWordWiderThanTheCardCanStillWrap() {
        made = RoomMade(text = "oak-\u200B" + "w".repeat(40) + "-\u200Bmaple")
        show()
        val result = layout()
        assertFalse(result.hasVisualOverflow)
        assertTrue(result.lineCount >= 4)
        assertEquals(4, result.getLineEnd(0))
    }

    @Test
    fun pinsKeepTheirSpacedDigitsAndPasswordsCanBreakAnywhere() {
        made = RoomMade(text = "5 1 4 8 2 0", large = true)
        show()
        rule.onNodeWithTag("made/value").assertTextEquals(made.text)
        assertEquals(34.sp, layout().layoutInput.style.fontSize)
        rule.runOnIdle { made = RoomMade(text = "a-B8_X" + "w".repeat(26)) }
        val result = layout()
        assertEquals(24.sp, result.layoutInput.style.fontSize)
        assertEquals(made.text, result.layoutInput.text.text)
        assertTrue(result.lineCount > 1)
        assertFalse(result.hasVisualOverflow)
    }
}
