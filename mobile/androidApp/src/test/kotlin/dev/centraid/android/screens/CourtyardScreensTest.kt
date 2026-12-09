package dev.centraid.android.screens

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import centraid.core.v1.CourtyardMark
import centraid.core.v1.PairLaptopState
import centraid.core.v1.WordCell
import centraid.core.v1.WordsEnterState
import centraid.core.v1.WordsGroup
import centraid.core.v1.WordsRestoreStep
import centraid.core.v1.WordsShowState
import dev.centraid.android.kit.CourtyardRooms
import dev.centraid.android.screens.pairing.PairLaptopPage
import dev.centraid.android.screens.words.WordsEntryScreen
import dev.centraid.android.screens.words.WordsShowScreen
import dev.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class CourtyardScreensTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun groups(): List<WordsGroup> = (0 until 4).map { group ->
        WordsGroup(
            mark = CourtyardMark(lit = 1 shl group),
            label = "Words ${group * 6 + 1}–${group * 6 + 6}",
            words = (1..6).map { i ->
                val position = group * 6 + i
                WordCell(position = position, word = "word$position", accessibility_label = "Word $position, word$position")
            },
        )
    }

    @Test
    fun theRecoveryKeyDrawsFourGroupsOfSixEachKeepingItsWordTags() {
        rule.setContent {
            CentraidTheme(dark = false) {
                WordsShowScreen(
                    WordsShowState(title = "Your recovery key", words = groups().flatMap { it.words }, groups = groups()),
                    onEvent = {},
                )
            }
        }
        for (group in 0 until 4) rule.onNodeWithTag("words-group-$group").assertIsDisplayed()
        rule.onNodeWithTag("words-word-1").assertIsDisplayed()
        rule.onNodeWithTag("words-word-24").assertExists()
    }

    @Test
    fun aRunningRestoreDrawsTheCourtyardAndEachStepsRoom() {
        rule.setContent {
            CentraidTheme(dark = false) {
                WordsEntryScreen(
                    WordsEnterState(
                        title = "Restoring your vault",
                        accessibility_label = "Restoring: two of four rooms back",
                        courtyard = CourtyardMark(lit = CourtyardRooms.A or CourtyardRooms.B),
                        footer = "Photos fill in as they arrive.",
                        steps = listOf(
                            WordsRestoreStep(title = "Recovery key", badge = "Opened", room = CourtyardMark(bar = true, lit = CourtyardRooms.A)),
                            WordsRestoreStep(title = "Photo previews", bar = true, milli = 620, room = CourtyardMark(bar = true, coming = CourtyardRooms.C)),
                        ),
                    ),
                    onEvent = {},
                )
            }
        }
        rule.onNodeWithTag("words-records").assertIsDisplayed()
        rule.onNodeWithTag("words-restore-footer").assertIsDisplayed()
    }

    @Test
    fun pairedJoinsThePhoneMarkAndTheDeviceTile() {
        rule.setContent {
            CentraidTheme(dark = false) {
                PairLaptopPage(
                    PairLaptopState(title = "Paired", joined = CourtyardMark(lit = CourtyardRooms.B), joined_device = "Study Mac"),
                    onEvent = {},
                    onDone = {},
                )
            }
        }
        rule.onNodeWithTag("pair-joined").assertIsDisplayed()
    }
}
