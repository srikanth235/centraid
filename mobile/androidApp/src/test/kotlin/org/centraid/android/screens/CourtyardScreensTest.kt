package org.centraid.android.screens

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import centraid.core.v1.Confirm
import centraid.core.v1.CourtyardMark
import centraid.core.v1.PairLaptopEvent
import centraid.core.v1.PairLaptopState
import centraid.core.v1.TransferEvent
import centraid.core.v1.TransferView
import centraid.core.v1.WordsMakeState
import centraid.core.v1.WordCell
import centraid.core.v1.WordsEnterState
import centraid.core.v1.WordsGroup
import centraid.core.v1.WordsRestoreStep
import centraid.core.v1.WordsSaveConfirmed
import centraid.core.v1.WordsSaveCopy
import centraid.core.v1.WordsShowEvent
import centraid.core.v1.WordsShowState
import org.centraid.android.kit.CourtyardRooms
import org.centraid.android.kit.TransferScreen
import org.centraid.android.screens.words.VaultWordsScreen
import org.centraid.android.screens.pairing.PairLaptopPage
import org.centraid.android.screens.words.WordsEntryScreen
import org.centraid.android.screens.words.WordsShowScreen
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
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
                    onDone = {},
                )
            }
        }
        for (group in 0 until 4) rule.onNodeWithTag("words-group-$group").assertIsDisplayed()
        rule.onNodeWithTag("words-word-1").assertIsDisplayed()
        rule.onNodeWithTag("words-word-24").assertExists()
    }

    @Test
    fun whereElseTheKeyIsStandsUnderTheWordsAndDoesNotMoveThem() {
        val beside = mutableStateOf("")
        rule.setContent {
            CentraidTheme(dark = false) {
                WordsShowScreen(
                    WordsShowState(
                        phase = WordsShowState.Phase.PHASE_SHOW,
                        title = "Your recovery key",
                        words = groups().flatMap { it.words },
                        groups = groups(),
                        beside_words = beside.value,
                    ),
                    onEvent = {},
                    onDone = {},
                )
            }
        }
        rule.onNodeWithTag("words-beside").assertDoesNotExist()
        val words = rule.onNodeWithTag("words-shown").getBoundsInRoot()
        val title = rule.onNodeWithTag("words-title").getBoundsInRoot()

        beside.value = "Also in this phone\u2019s secure storage only."

        rule.onNodeWithTag("words-beside").assertTextEquals(beside.value)
        val line = rule.onNodeWithTag("words-beside").getBoundsInRoot()
        assertEquals(words, rule.onNodeWithTag("words-shown").getBoundsInRoot())
        assertEquals(10f, (line.top - words.bottom).value, 1f)
        assertEquals(title.left, line.left)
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
    fun aRestoreAnswerKeepsItsLongTitleOnOneLineAndItsAnotherCodeButtonPlain() {
        rule.setContent {
            CentraidTheme(dark = false) {
                WordsEntryScreen(
                    WordsEnterState(
                        phase = WordsEnterState.Phase.PHASE_OFFER,
                        title = "Newest backup won\u2019t open",
                        primary_label = "Restore Sat 19 December",
                        another_label = "Type another code",
                        secondary_label = "Cancel",
                    ),
                    onEvent = {},
                )
            }
        }
        val layouts = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()
        rule.onNodeWithTag("words-title").fetchSemanticsNode().config
            .getOrNull(androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts)
        org.junit.Assert.assertEquals(1, layouts.single().lineCount)
        rule.onNodeWithTag("words-another").assertIsDisplayed()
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

    @Test
    fun completedRecoveryKeyClosesOnceAndDoesNotReportDismissal() {
        val state = mutableStateOf<WordsShowState?>(WordsShowState(title = "Recovery key"))
        var closed = 0
        var dismissed = 0
        rule.setContent {
            CentraidTheme(dark = false) {
                state.value?.let { current ->
                    WordsShowScreen(
                        current,
                        onEvent = { if (it.dismissed != null) dismissed++ },
                        onDone = { closed++ },
                    )
                }
            }
        }
        rule.runOnIdle {
            assertEquals(0, closed)
            state.value = WordsShowState(finished = true)
        }
        rule.runOnIdle {
            assertEquals(1, closed)
            state.value = WordsShowState(title = "Updated", finished = true)
        }
        rule.runOnIdle { state.value = null }
        rule.runOnIdle {
            assertEquals(1, closed)
            assertEquals(0, dismissed)
        }
    }

    @Test
    fun alreadyFinishedVaultCreationClosesOnFirstDraw() {
        var closed = 0
        rule.setContent {
            CentraidTheme(dark = false) {
                VaultWordsScreen(WordsMakeState(finished = true), onEvent = {}, onDone = { closed++ })
            }
        }
        rule.runOnIdle { assertEquals(1, closed) }
    }

    @Test
    fun makingAVaultShowsTheMarkWithItsWordsCentredUnderIt() {
        rule.setContent {
            CentraidTheme(dark = false) {
                VaultWordsScreen(
                    WordsMakeState(phase = WordsMakeState.Phase.PHASE_MAKING, title = "Making your vault", body = "This takes a moment."),
                    onEvent = {},
                    onDone = {},
                )
            }
        }
        val page = rule.onNodeWithTag("words-making").getUnclippedBoundsInRoot()
        val title = rule.onNodeWithTag("words-making-title").getUnclippedBoundsInRoot()
        assertEquals((page.left + page.right).value / 2, (title.left + title.right).value / 2, 1f)
        rule.onNodeWithText("This takes a moment.").assertIsDisplayed()
    }

    @Test
    fun pairingReadsTheWholeCommandAndDispatchesCancelFromTheHeader() {
        val events = mutableListOf<PairLaptopEvent>()
        val command = "centraid-gateway pair"
        rule.setContent {
            CentraidTheme(dark = false) {
                PairLaptopPage(
                    PairLaptopState(title = "Pair", command = command, secondary_label = "Cancel", primary_label = "Pair"),
                    onEvent = { events.add(it) },
                    onDone = {},
                )
            }
        }
        rule.onNodeWithContentDescription(command).assertIsDisplayed()
        rule.onNodeWithTag("pair-primary").assertIsNotEnabled()
        rule.onNodeWithTag("pair-secondary").assertIsDisplayed().performClick()
        rule.runOnIdle { assertEquals(PairLaptopEvent(secondary = PairLaptopEvent.Secondary()), events.single()) }
    }

    @Test
    fun savingTheRecoveryKeyAsksOnceAndSendsTheAnswer() {
        val events = mutableListOf<WordsShowEvent>()
        val warned = mutableStateOf(false)
        rule.setContent {
            CentraidTheme(dark = false) {
                WordsShowScreen(
                    WordsShowState(
                        phase = WordsShowState.Phase.PHASE_SHOW,
                        title = "Your recovery key",
                        groups = groups(),
                        words = groups().flatMap { it.words },
                        save_label = "Save a copy",
                        save_confirm = if (warned.value) Confirm(title = "Save to a file?", body = "Anyone who has it.", confirm_label = "Save file") else null,
                    ),
                    onEvent = { events.add(it) },
                    onDone = {},
                )
            }
        }
        rule.onNodeWithTag("words-save-copy").performClick()
        rule.runOnIdle {
            assertEquals(WordsShowEvent(save_copy = WordsSaveCopy()), events.single())
            events.clear()
            warned.value = true
        }
        rule.onNodeWithTag("confirm-primary").performClick()
        rule.runOnIdle { assertEquals(WordsShowEvent(save_confirmed = WordsSaveConfirmed()), events.first()) }
    }

    @Test
    fun exportIsOneKeyThatWaitsWhileTheFileIsMade() {
        val busy = mutableStateOf(true)
        val taps = mutableListOf<TransferEvent>()
        rule.setContent {
            CentraidTheme(dark = false) {
                TransferScreen(
                    view = TransferView(
                        title = "Export everything",
                        back_label = "Settings",
                        lede = "One zip file.",
                        action_label = "Export",
                        busy = busy.value,
                    ),
                    onEvent = { taps.add(it) },
                    onBack = {},
                )
            }
        }
        val key = rule.onNodeWithTag("transfer-export")
        key.assertIsNotEnabled()
        rule.runOnIdle { busy.value = false }
        key.assertIsEnabled().performClick()
        rule.runOnIdle { assertEquals(1, taps.size) }
    }
}
