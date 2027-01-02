package org.centraid.android.kit

import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.dp
import androidx.compose.ui.geometry.Offset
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
class KitSwipeRowTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val pressed = mutableListOf<String>()

    private fun draw() {
        rule.setContent {
            CentraidTheme(dark = false) {
                KitSwipeRow(
                    actions = listOf(
                        KitRowAction("details", "Details") { pressed += "details" },
                        KitRowAction("star", "Star", KitRowAction.Tone.Amber) { pressed += "star" },
                        KitRowAction("trash", "Move to trash", KitRowAction.Tone.Red, fullSwipe = true) { pressed += "trash" },
                    ),
                    modifier = Modifier.testTag("swipe"),
                ) {
                    Box(Modifier.fillMaxWidth().height(60.dp).background(Surface.card).testTag("foreground"))
                }
            }
        }
    }

    @Test
    fun theMenuKeepsItsOwnOrderAndTheSwipeKeepsIts() {
        val swipes = listOf(
            KitRowAction("star", "Star", KitRowAction.Tone.Amber) {},
            KitRowAction("trash", "Move to trash", KitRowAction.Tone.Red) {},
        )
        val menu = listOf("Open", "Star", "Share", "Move to trash")
        val all = swipes + menu.filter { it == "Open" || it == "Share" }.map { KitRowAction(it, it, menuOnly = true) {} }
        assertEquals(menu, menuOrdered(all, menu).map { it.label })
        assertEquals(listOf("Star", "Open", "Move to trash"), menuOrdered(swipes + KitRowAction("Open", "Open") {}, listOf("Open")).map { it.label })
    }

    @Test
    fun theMenuPutsAGlyphBeforeEachNameAndSetsTheTrashApart() {
        rule.setContent {
            CentraidTheme(dark = false) {
                KitSwipeRow(
                    actions = listOf(
                        KitRowAction("bare", "Bare", menuOnly = true) {},
                        KitRowAction("share", "Share", icon = "Share", menuOnly = true) {},
                        KitRowAction("star", "Star", icon = "Star", menuOnly = true) {},
                        KitRowAction("trash", "Move to trash", KitRowAction.Tone.Red, icon = "Trash", menuOnly = true) {},
                    ),
                    modifier = Modifier.testTag("swipe"),
                ) { Box(Modifier.fillMaxWidth().height(60.dp)) }
            }
        }
        rule.onNodeWithTag("swipe").performTouchInput { longClick() }
        val row = { id: String -> rule.onNodeWithTag("row-menu-$id").fetchSemanticsNode().boundsInRoot }
        val words = { label: String -> rule.onNodeWithText(label, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot.left }
        assertTrue(words("Share") > words("Bare"))
        assertEquals(words("Share"), words("Move to trash"), 0.5f)
        assertEquals(row("share").bottom, row("star").top, 0.5f)
        assertTrue(row("trash").top > row("star").bottom)
    }

    @Test
    fun theActionsReachTheRowHoweverFarItIsDragged() {
        draw()
        val bounds = { tag: String -> rule.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot }
        rule.onNodeWithTag("swipe").performTouchInput { down(Offset(right - 2f, centerY)) }
        for (step in 1..9) {
            rule.onNodeWithTag("swipe").performTouchInput { moveBy(Offset(-width * 0.1f, 0f)) }
            rule.waitForIdle()
            val row = bounds("swipe")
            val gap = bounds("row-action-details").left - (bounds("foreground").left + row.width)
            assertTrue("gap $gap at step $step", gap <= 1f)
            assertEquals(row.right, bounds("row-action-trash").right, 0.5f)
        }
        rule.onNodeWithTag("swipe").performTouchInput { cancel() }
    }

    private fun swipeBy(fraction: Float, millis: Long) {
        rule.onNodeWithTag("swipe").performTouchInput {
            val y = centerY
            swipe(Offset(right - 2f, y), Offset(right - 2f - width * fraction, y), millis)
        }
        rule.waitForIdle()
    }

    private fun foregroundLeft() = rule.onNodeWithTag("foreground", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot.left

    @Test
    fun hiddenButtonsAreAbsentUntilRevealAndDisappearAfterAction() {
        draw()
        val action = rule.onNodeWithTag("row-action-star", useUnmergedTree = true)
        action.assertDoesNotExist()
        val semantics = rule.onNode(SemanticsMatcher.keyIsDefined(SemanticsActions.CustomActions))
            .fetchSemanticsNode().config[SemanticsActions.CustomActions]
        assertEquals(listOf("Details", "Star", "Move to trash"), semantics.map { it.label })
        swipeBy(0.3f, 800)
        action.performClick()
        rule.waitForIdle()
        assertEquals(listOf("star"), pressed)
        action.assertDoesNotExist()
    }

    @Test
    fun aFastPartialSwipeRevealsTheActionsAndLeavesThemOpen() {
        draw()
        swipeBy(0.45f, 10)
        assertTrue("row opened: ${foregroundLeft()}", foregroundLeft() < -1f)
        assertEquals(emptyList<String>(), pressed)
    }

    @Test
    fun aShortSlowSwipeRevealsTheActionsAndLeavesThemOpen() {
        draw()
        swipeBy(0.3f, 800)
        assertTrue("row opened: ${foregroundLeft()}", foregroundLeft() < -1f)
        assertEquals(emptyList<String>(), pressed)
    }

    @Test
    fun aSwipeAcrossTheRowMovesItToTheTrashOnce() {
        draw()
        swipeBy(0.9f, 10)
        assertEquals(listOf("trash"), pressed)
        assertEquals(0f, foregroundLeft(), 1f)
    }

    @Test
    fun aFingerLandingOnASettlingRowTakesItOver() {
        draw()
        rule.mainClock.autoAdvance = false
        swipeBy(0.45f, 10)
        rule.onNodeWithTag("swipe").performTouchInput {
            down(Offset(left + 20f, centerY))
            moveBy(Offset(width * 0.1f, 0f))
        }
        rule.mainClock.advanceTimeByFrame()
        val held = foregroundLeft()
        rule.mainClock.advanceTimeBy(1_000)
        assertEquals("held=$held now=${foregroundLeft()}", held, foregroundLeft(), 1f)
        rule.onNodeWithTag("swipe").performTouchInput { up() }
    }
}
