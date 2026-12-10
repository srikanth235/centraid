package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.core.view.drawToBitmap
import androidx.compose.ui.platform.LocalView
import android.view.View
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import centraid.core.v1.Room
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomTab
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomField
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoInfo
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichSpanKind
import centraid.core.v1.RoomText
import dev.centraid.android.kit.KitRowAction
import dev.centraid.android.kit.KitSwipeRow
import dev.centraid.android.kit.Surface
import dev.centraid.android.theme.CentraidTheme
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
class QaRegressionTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun normalPhotoViewingKeepsItsImageVisibleAcrossInfoRoundTrip() {
        var details by mutableStateOf(false)
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    room = Room(
                        key = "photos/photo/fixture", kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                        ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = RoomPhotoGrid(viewer = RoomPhotoViewer(
                            title = "Today", current = RoomMedia(), owns_chrome = true,
                            info = RoomPhotoInfo(), details_open = details,
                        ))))),
                    ),
                    onTap = {}, onChange = {}, modifier = Modifier.height(600.dp),
                )
            }
        }
        fun assertStageFits() {
            rule.onNodeWithTag("photo-viewer-stage").assertIsDisplayed()
            val stage = rule.onNodeWithTag("photo-viewer-stage").fetchSemanticsNode().boundsInRoot
            val room = rule.onNodeWithTag("room-photos/photo/fixture").fetchSemanticsNode().boundsInRoot
            assertTrue("photo has a usable height", stage.height > 200f)
            assertTrue("stage fits its viewport", stage.bottom <= room.bottom)
        }
        assertStageFits()
        rule.runOnIdle { details = true }
        assertStageFits()
        rule.runOnIdle { details = false }
        assertStageFits()
    }

    @Test
    fun notePillsAndChecklistUseTheCoreActions() {
        val taps = mutableListOf<String>()
        val line = RoomRichLine(
            kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK, toggle_selector_id = "check/0", a11y_label = "Pack",
            spans = listOf(
                RoomRichSpan(text = "Pack "),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_LINK, text = "Itinerary", hue_key = "docs", selector_id = "link/doc"),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING, text = "Unwritten", selector_id = "missing/1"),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED, text = "Old plan"),
            ),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomRichText(listOf(line), taps::add) } }
        rule.onNodeWithTag("check/0").assertHasClickAction().performClick()
        rule.onNodeWithTag("link/doc", useUnmergedTree = true).assertHasClickAction().performClick()
        rule.onNodeWithTag("missing/1", useUnmergedTree = true).assertHasClickAction().performClick()
        rule.onNodeWithText("Old plan", useUnmergedTree = true).assertHasNoClickAction()
        assertEquals(listOf("check/0", "link/doc", "missing/1"), taps)
    }

    @Test
    fun noteTagsFollowTheTitleAndTheRenderedBodyCanBeEdited() {
        val edits = mutableListOf<String>()
        val editor = RoomNoteEditor(
            selector_id = "editor", title = "Trip", body = "Pack", chips = listOf(RoomChip(label = "travel", remove_selector_id = "tag/remove")),
            rich = listOf(RoomRichLine(spans = listOf(RoomRichSpan(text = "Pack")))),
        )
        rule.setContent {
            CentraidTheme(dark = false) { NoteEditorCanvas(editor, {}, { it.note_edit?.let { edit -> edits.add(edit.body) } }) }
        }
        val title = rule.onNodeWithTag("editor-title").fetchSemanticsNode().boundsInRoot
        val tags = rule.onNodeWithTag("note-editor-tags").fetchSemanticsNode().boundsInRoot
        val body = rule.onNodeWithTag("editor-rendered").fetchSemanticsNode().boundsInRoot
        assertTrue(title.bottom <= tags.top)
        assertTrue(tags.bottom <= body.top)
        rule.onNodeWithTag("editor-rendered").performClick()
        rule.onNodeWithTag("editor-body").performTextInput(" more")
        assertEquals("Pack more", edits.last())
    }

    @Test
    fun focusedCaptureRevealsItsDuePreviewTogetherWithTheInput() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.height(300.dp).verticalScroll(rememberScrollState()).testTag("capture-scroll")) {
                    Spacer(Modifier.height(500.dp))
                    RoomTextField(
                        field = RoomField(selector_id = "field/quick", note = "Due tomorrow"),
                        text = RoomText(value_ = "Pack tomorrow"), onTap = {}, onChange = {},
                    )
                }
            }
        }
        rule.onNodeWithTag("field/quick-input").performScrollTo().performClick()
        rule.waitForIdle()
        rule.onNodeWithTag("field/quick-note").assertIsDisplayed()
        val preview = rule.onNodeWithTag("field/quick-note").fetchSemanticsNode().boundsInRoot
        val viewport = rule.onNodeWithTag("capture-scroll").fetchSemanticsNode().boundsInRoot
        assertTrue("due preview stays within the viewport", preview.bottom <= viewport.bottom)
    }

    @Test
    fun rowActionsDoNotEnlargeTheUnswipedForeground() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Box(Modifier.height(400.dp)) {
                    KitSwipeRow(listOf(KitRowAction("trash", "Move to trash", KitRowAction.Tone.Red, onPress = {})), Modifier.testTag("swipe")) {
                        Box(Modifier.fillMaxWidth().height(48.dp).background(Surface.card).testTag("foreground"))
                    }
                }
            }
        }
        val row = rule.onNodeWithTag("swipe").fetchSemanticsNode().boundsInRoot
        val foreground = rule.onNodeWithTag("foreground", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertEquals(foreground.height, row.height, 0.5f)
    }

    @Test
    fun appBandExposesTheSameSelectorsItDispatches() {
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomBandSlot(RoomBand(home_selector_id = "band/home", more_selector_id = "band/more", tabs = listOf(
                    RoomTab(selector_id = "tab/notes", label = "Notes", icon = "FileText"),
                )), taps::add)
            }
        }
        rule.onNodeWithTag("band/home").performClick()
        rule.onNodeWithTag("tab/notes").performClick()
        rule.onNodeWithTag("band/more").performClick()
        assertEquals(listOf("band/home", "tab/notes", "band/more"), taps)
    }

    @Test
    fun rootAddHasAFilledInkSurface() {
        lateinit var composeView: View
        rule.setContent {
            composeView = LocalView.current
            CentraidTheme(dark = false) {
                RoomView(Room(key = "people", kind = RoomKind.ROOM_KIND_APP_PLACE,
                    header_ = RoomHeader(title = "People", keys = listOf(RoomKey(selector_id = "key/add", role = RoomKeyRole.ROOM_KEY_ROLE_ADD, icon = "Plus", label = "Add person", enabled = true))),
                    ready = RoomReady()), onTap = {}, onChange = {})
            }
        }
        val bounds = rule.onNodeWithTag("key/add").fetchSemanticsNode().boundsInRoot
        val image = rule.runOnIdle { composeView.drawToBitmap() }
        val pixel = Color(image.getPixel((bounds.left + bounds.width * 0.3f).toInt(), (bounds.top + bounds.height * 0.3f).toInt()))
        assertTrue("Add is filled, not an outline", pixel.red < 0.3f && pixel.green < 0.3f && pixel.blue < 0.3f)
    }
}
