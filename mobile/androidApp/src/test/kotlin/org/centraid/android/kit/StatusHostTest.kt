package org.centraid.android.kit

import android.view.accessibility.AccessibilityManager
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import centraid.core.v1.StatusKind
import centraid.core.v1.StatusLine as StatusLineMessage
import org.centraid.android.theme.CentraidTheme
import org.centraid.design.CentraidGeometry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w375dp-h812dp-xhdpi", sdk = [34])
class StatusHostTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun bounds(tag: String) = rule.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot()

    @Test
    fun visibleUndoFollowsTouchExplorationChanges() {
        val manager = shadowOf(rule.activity.getSystemService(AccessibilityManager::class.java))
        val fade = CentraidGeometry.STATUS_FADE_SECONDS * 1000L
        rule.mainClock.autoAdvance = false
        rule.setContent {
            CentraidTheme(dark = false) {
                StatusLine(
                    StatusLineMessage(sentence = "Saved", action_label = "Undo", kind = StatusKind.STATUS_KIND_DONE),
                    onAct = {},
                )
            }
        }
        rule.mainClock.advanceTimeBy(fade / 2)
        rule.onNodeWithText("Undo").assertIsDisplayed()
        rule.runOnIdle { manager.setTouchExplorationEnabled(true) }
        rule.waitForIdle()
        rule.mainClock.advanceTimeByFrame()
        rule.onNodeWithText("Undo").assertIsDisplayed()
        rule.mainClock.advanceTimeBy(fade * 2)
        rule.onNodeWithText("Undo").assertIsDisplayed()
        rule.runOnIdle { manager.setTouchExplorationEnabled(false) }
        rule.waitForIdle()
        rule.mainClock.advanceTimeByFrame()
        rule.mainClock.advanceTimeBy(fade / 2)
        rule.onNodeWithText("Undo").assertIsDisplayed()
        rule.mainClock.advanceTimeBy(fade)
        rule.onNodeWithText("Undo").assertDoesNotExist()
    }

    @Test
    fun aPlainMessageAndARoomReceiptFitTheirWordsAndKeepTheSameSpacing() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    StatusLine("Item saved")
                    StatusLine(StatusLineMessage(sentence = "Item saved"))
                }
            }
        }
        val text = bounds("room-status")
        val receipt = bounds("room-status-line")
        assertEquals(text.left, receipt.left)
        assertEquals(text.width, receipt.width)
        assertTrue(text.width.value < 250f)
        assertEquals(44f, text.height.value, 0.5f)
        assertEquals(8f, (receipt.top - text.bottom).value, 0.5f)
    }

    @Test
    fun theProgressActionUsesTheSamePillAndCanBeDismissedSeparately() {
        var taps = 0
        var dismissals = 0
        rule.setContent {
            CentraidTheme(dark = true) {
                ProgressStatusLine(
                    "Adding files", permille = 310, actionLabel = "Pause",
                    onAct = { taps++ }, onDismiss = { dismissals++ },
                )
            }
        }
        val plate = bounds("room-progress-line-act-pill")
        val message = bounds("room-progress-line")
        assertEquals(32f, plate.height.value, 0.5f)
        assertEquals(6f, (message.right - plate.right).value, 0.5f)
        rule.onNodeWithTag("room-progress-line-act").performClick()
        assertEquals(1, taps)
        assertEquals(0, dismissals)
        rule.onNodeWithTag("room-progress-line").performTouchInput { swipeLeft() }
        rule.waitForIdle()
        assertEquals(1, dismissals)
        assertEquals(1, taps)
        rule.onNodeWithTag("room-progress-line").assertDoesNotExist()
    }

    @Test
    fun aShortDismissActionMovesBelowTheWarningAtLargestText() {
        val words = "Some files could not be imported"
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, 2f)) {
                    StatusLine(StatusLineMessage(sentence = words, refused = true), offerDismiss = true)
                }
            }
        }
        val sentence = rule.onNodeWithText(words, useUnmergedTree = true).getUnclippedBoundsInRoot()
        val button = bounds("room-status-dismiss")
        assertTrue(button.top >= sentence.bottom)
        rule.onNodeWithTag("room-status-dismiss").assertIsDisplayed().performClick()
        rule.onNodeWithTag("room-status-line").assertDoesNotExist()
    }
}
