package dev.centraid.android.screens

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import centraid.core.v1.TransferRow
import centraid.core.v1.TransferView
import dev.centraid.android.kit.TransferScreen
import dev.centraid.android.theme.CentraidTheme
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
class TransferRowTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun draw(label: String, value: String) {
        val view = TransferView(
            title = "Export everything",
            rows = listOf(TransferRow(key = "all", label = label, value_ = value, tappable = true, icon_key = "Upload")),
        )
        rule.setContent { CentraidTheme(dark = false) { TransferScreen(view, onEvent = {}, onBack = {}) } }
    }

    private fun bounds(text: String) =
        rule.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot

    @Test
    fun aValueThatDoesNotFitBesideTheTitleGoesUnderIt() {
        draw("Everything on this phone", "8 apps; Locker exports on its own")
        val label = bounds("Everything on this phone")
        val value = bounds("8 apps; Locker exports on its own")
        assertTrue("stacked: $label over $value", value.top >= label.bottom)
        assertTrue("the title keeps the row: $label", label.width > label.height * 4)
    }

    @Test
    fun aShortValueStaysBesideItsTitle() {
        draw("Notes", "12")
        assertTrue(bounds("12").left >= bounds("Notes").right)
    }
}
