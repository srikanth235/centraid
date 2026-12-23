package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
import centraid.core.v1.RoomBanner
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomHero
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomProse
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichSpanKind
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomSteps
import centraid.core.v1.RoomTone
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
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomVersionAndFirstUseBlocksTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun show(vararg blocks: RoomBlock, taps: MutableList<String> = mutableListOf()) {
        val room = Room(
            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
            key = "locker/example",
            ready = RoomReady(blocks = blocks.toList()),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = taps::add, onChange = {})
            }
        }
    }

    @Test
    fun aNoteVersionWithNoChangesStillDrawsItsChecklistRatherThanItsMarks() {
        show(
            RoomBlock(
                prose = RoomProse(
                    text = "- [x] Book the flights",
                    rich = listOf(
                        RoomRichLine(
                            kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK,
                            done = true,
                            spans = listOf(RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TEXT, text = "Book the flights")),
                        ),
                    ),
                ),
            ),
        )
        rule.onNodeWithText("Book the flights").assertIsDisplayed()
        rule.onNodeWithText("- [x]", substring = true).assertDoesNotExist()
    }

    @Test
    fun anEarlierVersionPageSpeaksItsBandAndRestsOnAFootWithCloseBesideRestoreThisVersion() {
        val taps = mutableListOf<String>()
        show(
            RoomBlock(banner = RoomBanner(title = "As it was on Mon 3 March", body = "Read only. Restore this version to use it.")),
            RoomBlock(
                section = RoomSection(
                    selector_id = "section/version-foot",
                    pinned = true,
                    ruled = true,
                    blocks = listOf(
                        RoomBlock(
                            actions = RoomActions(
                                actions = listOf(
                                    RoomAction(selector_id = "version/close", label = "Close", enabled = true),
                                    RoomAction(selector_id = "version/restore", label = "Restore this version", primary = true, enabled = true),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
            taps = taps,
        )

        rule.onNodeWithText("As it was on Mon 3 March").assertIsDisplayed()
        rule.onNodeWithText("Read only. Restore this version to use it.").assertIsDisplayed()
        rule.onNodeWithText("Close").assertIsDisplayed()
        rule.onNodeWithText("Restore this version").assertIsDisplayed().performClick()
        assertEquals(listOf("version/restore"), taps)
    }

    @Test
    fun aWarningBandNamesItsWordsAndAnExportCardCarriesItsNotes() {
        show(
            RoomBlock(banner = RoomBanner(title = "This file is not encrypted.", tone = RoomTone.ROOM_TONE_WARNING, icon = "AlertCircle")),
            RoomBlock(
                facts = RoomFacts(
                    facts = listOf(
                        RoomFact(label = "What leaves", value_ = "23 items", note = "Includes your passwords and other secrets."),
                        RoomFact(label = "Format", value_ = "JSON"),
                    ),
                ),
            ),
        )

        rule.onNodeWithText("This file is not encrypted.").assertIsDisplayed()
        rule.onNodeWithText("What leaves").assertIsDisplayed()
        rule.onNodeWithText("23 items").assertIsDisplayed()
        rule.onNodeWithText("Includes your passwords and other secrets.").assertIsDisplayed()
        rule.onNodeWithText("Format").assertIsDisplayed()
    }

    @Test
    fun anAccessLineSaysOneSentenceAndItsKeyOpensSettings() {
        val taps = mutableListOf<String>()
        show(
            RoomBlock(
                banner = RoomBanner(
                    title = "Centraid can’t see your contacts.",
                    tone = RoomTone.ROOM_TONE_NEUTRAL,
                    action = RoomAction(selector_id = "access/settings", label = "Open Settings", enabled = true),
                ),
            ),
            taps = taps,
        )

        rule.onNodeWithText("Centraid can’t see your contacts.").assertIsDisplayed()
        rule.onNodeWithText("Open Settings").performClick()
        assertEquals(listOf("access/settings"), taps)
    }

    @Test
    fun theStepsReadAsOneSentenceAndTheStarAfterAHeroTitleIsSpoken() {
        show(
            RoomBlock(steps = RoomSteps(total = 2, reached = 1, label = "Step 1 of 2")),
            RoomBlock(hero = RoomHero(title = "GitHub", starred = "Starred")),
        )

        rule.onNodeWithTag("block-steps").assertIsDisplayed()
        rule.onNodeWithContentDescription("Step 1 of 2").assertIsDisplayed()
        rule.onNodeWithText("GitHub").assertIsDisplayed()
        rule.onNodeWithContentDescription("Starred").assertIsDisplayed()
    }
}
