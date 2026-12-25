package org.centraid.android.kit

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import centraid.core.v1.StatusKind
import centraid.core.v1.StatusLine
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
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class StatusLineFitTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun theVerbStaysOnOneLineAndALongSentenceWraps() {
        val long = "Moved the quarterly planning reminder to the trash"
        rule.setContent {
            CentraidTheme(dark = false) {
                StatusLine(
                    StatusLine(sentence = long, action_label = "Undo", kind = StatusKind.STATUS_KIND_DONE),
                    Modifier.width(240.dp),
                    onAct = {},
                )
            }
        }
        val verb = rule.onNodeWithText("Undo", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val sentence = rule.onNodeWithText(long, useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(verb.height < 30.dp)
        assertTrue(sentence.height > verb.height * 2)
        assertTrue(rule.onNodeWithTag("room-status-act", useUnmergedTree = true).getUnclippedBoundsInRoot().left >= sentence.right)
    }

    @Test
    fun aKeyOfAFewWordsStandsUnderTheSentenceAndInsideTheMessage() {
        val offer = "Do the same for all Corner Grocer and Sons of Bengaluru"
        rule.setContent {
            CentraidTheme(dark = false) {
                StatusLine(
                    StatusLine(sentence = "Filed under Groceries", action_label = offer, kind = StatusKind.STATUS_KIND_DONE),
                    Modifier.width(320.dp),
                    onAct = {},
                )
            }
        }
        val key = rule.onNodeWithText(offer, useUnmergedTree = true).getUnclippedBoundsInRoot()
        val sentence = rule.onNodeWithText("Filed under Groceries", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val message = rule.onNodeWithTag("room-status-line", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(key.top >= sentence.bottom)
        assertTrue(key.right <= message.right && key.bottom <= message.bottom)
    }
}
