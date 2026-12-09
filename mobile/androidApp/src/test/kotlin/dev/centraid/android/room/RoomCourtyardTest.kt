package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import centraid.core.v1.CourtyardMark
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomIntro
import centraid.core.v1.RoomIntroPoint
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomProgress
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomSetup
import centraid.core.v1.RoomSetupStep
import dev.centraid.android.kit.CourtyardRooms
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
@Config(qualifiers = "w411dp-h891dp-xhdpi-v34", sdk = [34])
class RoomCourtyardTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun show(block: RoomBlock, taps: MutableList<String> = mutableListOf()) {
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "courtyard/example",
            ready = RoomReady(blocks = listOf(block)),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = taps::add, onChange = {})
            }
        }
    }

    private fun setup(settle: String = "") = RoomBlock(
        setup = RoomSetup(
            title = "Finish your courtyard",
            body = "Each room you set up fills in the mark.",
            mark = CourtyardMark(lit = CourtyardRooms.A or CourtyardRooms.B, coming = CourtyardRooms.C, outline = true),
            mark_label = "Two of four rooms ready",
            settle_selector_id = settle,
            steps = listOf(
                RoomSetupStep(room = CourtyardMark(bar = true, lit = CourtyardRooms.A), title = "Apps connected", detail = "Calendar, Photos, People", done = true),
                RoomSetupStep(room = CourtyardMark(bar = true, lit = CourtyardRooms.B), title = "Backed up", detail = "Study Mac", done = true),
                RoomSetupStep(
                    room = CourtyardMark(bar = true, coming = CourtyardRooms.C),
                    title = "Chat assistant",
                    action = RoomAction(selector_id = "setup/assistant", label = "Download", enabled = true),
                ),
                RoomSetupStep(
                    room = CourtyardMark(bar = true),
                    title = "Your data",
                    action = RoomAction(selector_id = "setup/import", label = "Import", enabled = true, quiet = true),
                ),
            ),
        ),
    )

    @Test
    fun theSetupCardDrawsRustsMarkStepsAndPills() {
        val taps = mutableListOf<String>()
        show(setup(), taps)
        rule.onNodeWithTag("block-setup").assertIsDisplayed()
        rule.onNodeWithText("Two of four rooms ready").assertIsDisplayed()
        rule.onNodeWithTag("setup/assistant").assertTextContains("Download").performClick()
        rule.onNodeWithTag("setup/import").assertTextContains("Import").performClick()
        assertEquals(listOf("setup/assistant", "setup/import"), taps)
    }

    @Test
    fun theSetupCardSettlesAndThenSendsRustsSelector() {
        val taps = mutableListOf<String>()
        rule.mainClock.autoAdvance = false
        show(setup(settle = "setup/settled"), taps)
        rule.mainClock.advanceTimeBy(100)
        assertEquals(emptyList<String>(), taps)
        rule.mainClock.advanceTimeBy(1_000)
        assertEquals(listOf("setup/settled"), taps)
    }

    @Test
    fun aWelcomeRowDrawsItsRoomAsTheMarkAndKeepsItsWords() {
        show(
            RoomBlock(
                intro = RoomIntro(
                    title = "Welcome to Centraid",
                    body = "Apps, Backups, Chat and your Data: four rooms of one courtyard, all yours.",
                    points = listOf(
                        RoomIntroPoint(title = "Apps, on this phone", body = "Photos, notes, documents.", glyph = RoomGlyph(mark = CourtyardMark(lit = CourtyardRooms.A))),
                        RoomIntroPoint(title = "Backups, encrypted", body = "Pair a backup device.", glyph = RoomGlyph(mark = CourtyardMark(lit = CourtyardRooms.B))),
                    ),
                    primary = RoomAction(selector_id = "intro/start", label = "Get started", enabled = true),
                ),
            ),
        )
        rule.onNodeWithTag("block-intro").assertIsDisplayed()
        rule.onNodeWithContentDescription("Centraid").assertIsDisplayed()
    }

    @Test
    fun aLongWaitDrawsTheCourtyardLoaderInPlaceOfTheBar() {
        show(RoomBlock(progress = RoomProgress(label = "Downloading the assistant", courtyard = true)))
        rule.onNodeWithTag("block-progress").assertIsDisplayed()
        rule.onNodeWithContentDescription("Downloading the assistant").assertIsDisplayed()
    }
}
