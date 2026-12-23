package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.input.TextFieldValue
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w360dp-h740dp-xhdpi", sdk = [34])
class NoteChecklistPitchTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var markPx = 0

    private fun layoutOf(body: String): TextLayoutResult {
        var result: TextLayoutResult? = null
        rule.setContent {
            CentraidTheme(dark = false) {
                val density = LocalDensity.current
                val size = kitTextStyle(KitType.Row).fontSize
                val measurer = rememberTextMeasurer()
                val style = kitTextStyle(KitType.Row)
                markPx = measurer.measure("12.", style).size.width
                val transformation = MarkdownHighlightTransformation(
                    Color.Black, Color.Gray, NoteChipPaints(emptyMap(), NoteChipPaint(Color.Blue, Color.Cyan)), Color.White,
                    -1..-1, density, size, { measurer.measure(it, style).size.width },
                )
                BasicTextField(
                    value = TextFieldValue(body),
                    onValueChange = {},
                    textStyle = kitTextStyle(KitType.Row),
                    visualTransformation = transformation,
                    onTextLayout = { result = it },
                )
            }
        }
        rule.waitForIdle()
        return checkNotNull(result)
    }

    private fun pitchPx() = NOTE_CHECK_PITCH.value * rule.activity.resources.displayMetrics.density

    private fun textLines(layout: TextLayoutResult): List<Int> =
        (0 until layout.lineCount).filter {
            layout.layoutInput.text.text.substring(layout.getLineStart(it), layout.getLineEnd(it)).any(Char::isLetter)
        }

    @Test
    fun consecutiveChecklistLinesSitOneReadingPitchApart() {
        val layout = layoutOf("- [ ] one\n- [x] two\n- [ ] three")
        val lines = textLines(layout)
        assertEquals(3, lines.size)
        lines.zipWithNext().forEach { (a, b) ->
            assertEquals(pitchPx(), layout.getLineTop(b) - layout.getLineTop(a), 6f)
        }
    }

    @Test
    fun aChecklistAtTheEndOfTheTextAddsNoEmptyLine() {
        val layout = layoutOf("- [ ] one\n- [ ] two")
        assertEquals(2 * pitchPx(), layout.size.height.toFloat(), 6f)
    }

    @Test
    fun aNormalLineAfterTheListStartsOnePitchBelowTheItem() {
        val layout = layoutOf("- [ ] one\nplain\nmore")
        val lines = textLines(layout)
        assertEquals(3, lines.size)
        assertEquals(pitchPx(), layout.getLineTop(lines[1]) - layout.getLineTop(lines[0]), 6f)
        val plain = layout.getLineBottom(lines[1]) - layout.getLineTop(lines[1])
        assertEquals(plain, layout.getLineBottom(lines[2]) - layout.getLineTop(lines[2]), 1f)
    }

    private fun dpPx(dp: Float) = dp * rule.activity.resources.displayMetrics.density

    @Test
    fun aNumberedLinesWordsStandWhereReadingDrawsThem() {
        val body = "12. one"
        val layout = layoutOf(body)
        val words = layout.getHorizontalPosition(layout.layoutInput.text.text.indexOf("one"), usePrimaryDirection = true)
        assertEquals(markPx + dpPx(NOTE_LIST_GAP.value), words, 2f)
    }

    @Test
    fun consecutiveLinesAreReadingsLinePlusItsGapApart() {
        val layout = layoutOf("one\ntwo")
        val lines = textLines(layout)
        val own = layout.getLineBottom(lines[0]) - layout.getLineTop(lines[0])
        assertEquals(own + dpPx(6f), layout.getLineTop(lines[1]) - layout.getLineTop(lines[0]), dpPx(2f))
    }

    @Test
    fun aBlankLineBetweenParagraphsCostsReadingsBlockGap() {
        val layout = layoutOf("one\n\ntwo")
        val lines = textLines(layout)
        val own = layout.getLineBottom(lines[0]) - layout.getLineTop(lines[0])
        assertEquals(own + dpPx(18f), layout.getLineTop(lines[1]) - layout.getLineTop(lines[0]), dpPx(2f))
    }
}
