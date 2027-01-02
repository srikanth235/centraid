package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onRoot
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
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
import org.centraid.android.kit.CourtyardRooms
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
@Config(qualifiers = "w411dp-h891dp-xhdpi-v34", sdk = [34])
class RoomCourtyardTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private lateinit var view: View

    private fun show(block: RoomBlock, taps: MutableList<String> = mutableListOf()) {
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "courtyard/example",
            ready = RoomReady(blocks = listOf(block)),
        )
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = taps::add, onChange = {})
            }
        }
    }

    @Test
    fun theDayOneCardDrawsTheNextStepAndOpensTheCourtyard() {
        val taps = mutableListOf<String>()
        show(
            RoomBlock(
                setup = RoomSetup(
                    title = "Finish setting up",
                    body = "Next: Connect your apps",
                    progress = "1 of 4 set up",
                    selector_id = "setup/open",
                ),
            ),
            taps,
        )
        rule.onNodeWithText("Next: Connect your apps").assertIsDisplayed()
        rule.onNodeWithText("1 of 4 set up").assertIsDisplayed()
        rule.onNodeWithTag("block-setup").performClick()
        assertEquals(listOf("setup/open"), taps)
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

    private fun welcome() = RoomBlock(
        intro = RoomIntro(
            title = "Welcome to Centraid",
            body = "Your apps, backups, chat and data, all yours.",
            points = listOf(
                RoomIntroPoint(title = "Apps, on this phone", body = "Photos, notes, documents, money and more, with no account to make."),
                RoomIntroPoint(title = "Backups, encrypted", body = "Pair a backup device. It keeps a copy it can’t open."),
                RoomIntroPoint(title = "Chat, kept private", body = "Ask about your own things. It never leaves this phone."),
                RoomIntroPoint(title = "Data, always yours", body = "Import and export all of it, in open formats, any time."),
            ),
            primary = RoomAction(selector_id = "welcome/start", label = "Get started", enabled = true),
            secondary = RoomAction(selector_id = "welcome/restore", label = "Restore backup", enabled = true),
        ),
    )

    private fun assertWelcomeStandsStill() {
        show(welcome())
        rule.waitForIdle()
        val range = rule.onNodeWithTag("room-scroll-content").fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange]
        val page = rule.onNodeWithTag("block-intro").getUnclippedBoundsInRoot()
        val scroll = rule.onNodeWithTag("room-scroll-content").getUnclippedBoundsInRoot()
        assertEquals("page ${page.bottom - page.top} in ${scroll.bottom - scroll.top}", 0f, range.maxValue())
        rule.onNodeWithTag("welcome/start").assertIsDisplayed()
        rule.onNodeWithTag("welcome/restore").assertIsDisplayed()
    }

    @Test
    fun welcomeFitsATallPhoneWithoutScrolling() = assertWelcomeStandsStill()

    @Test
    @Config(qualifiers = "w411dp-h707dp-xhdpi-v34", sdk = [34])
    fun welcomeFitsAShortPhoneWithoutScrolling() = assertWelcomeStandsStill()

    @Test
    @Config(qualifiers = "w360dp-h700dp-xhdpi-v34", sdk = [34])
    fun welcomeFitsASmallPhoneWithoutScrolling() = assertWelcomeStandsStill()

    @Test
    @Config(qualifiers = "w360dp-h660dp-xhdpi-v34", sdk = [34])
    fun compactWelcomeKeepsRestoreAboveTheNavigationBar() {
        val taps = mutableListOf<String>()
        show(welcome(), taps)
        val bar = 96
        rule.runOnUiThread {
            val insets = WindowInsetsCompat.Builder()
                .setInsets(WindowInsetsCompat.Type.navigationBars(), Insets.of(0, 0, 0, bar))
                .build()
            ViewCompat.dispatchApplyWindowInsets(view, insets)
        }
        val screen = rule.onRoot().fetchSemanticsNode().boundsInRoot
        val restore = rule.onNodeWithTag("welcome/restore")
        assertTrue(restore.fetchSemanticsNode().boundsInRoot.bottom <= screen.bottom - bar)
        restore.performClick()
        assertEquals(listOf("welcome/restore"), taps)
    }

    @Test
    fun aLongWaitDrawsTheCourtyardLoaderInPlaceOfTheBar() {
        show(RoomBlock(progress = RoomProgress(label = "Downloading the assistant", courtyard = true)))
        rule.onNodeWithTag("block-progress").assertIsDisplayed()
        rule.onNodeWithContentDescription("Downloading the assistant").assertIsDisplayed()
    }
}
