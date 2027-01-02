package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomMediaKind
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomPhotoSlider
import centraid.core.v1.RoomPhotoStage
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoStripItem
import centraid.core.v1.RoomPhotoVerb
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomProse
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomStatusLine
import centraid.core.v1.RoomThumb
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.media3.exoplayer.ExoPlayer
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.MediaPlayback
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
@Config(qualifiers = "w375dp-h812dp-xhdpi", sdk = [34])
class PhotoNoticeLayoutTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()

    private fun bounds(tag: String) =
        rule.onNodeWithTag(tag, useUnmergedTree = true).assertIsDisplayed().fetchSemanticsNode().boundsInRoot

    private fun tap(tag: String) {
        rule.onNodeWithTag(tag).performTouchInput { click(center) }
        rule.runOnIdle { assertEquals(listOf(tag), taps) }
    }

    private fun showViewer(video: Boolean) {
        val strip = List(7) { index ->
            RoomPhotoStripItem(index = index, current = index == 3, thumb = RoomThumb(ref = "item-$index"))
        }
        val viewer = RoomPhotoViewer(
            title = "Wednesday 9 December",
            owns_chrome = true,
            tile_selector_id = "tile/item-3",
            close_selector_id = "close",
            index = 3,
            count = strip.size,
            strip = strip,
            current = RoomMedia(
                thumb = strip[3].thumb,
                kind = if (video) RoomMediaKind.ROOM_MEDIA_KIND_VIDEO else RoomMediaKind.ROOM_MEDIA_KIND_IMAGE,
            ),
            toolbar = listOf("Share", "Star", "Info", "Edit", "Trash").map { icon ->
                RoomPhotoVerb(
                    action = RoomAction(
                        selector_id = "viewer/verb/${icon.lowercase()}",
                        label = icon,
                        icon = icon,
                        enabled = !video || icon != "Edit",
                    ),
                )
            },
        )
        val line = if (video) {
            RoomStatusLine(sentence = "Starred", action_label = "Undo", action_selector_id = "status/undo")
        } else {
            RoomStatusLine(sentence = "Undone")
        }
        val room = Room(
            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
            key = "photos/photo/item-3",
            hue_key = "photos",
            status_line = line,
            ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = RoomPhotoGrid(viewer = viewer)))),
        )
        val resolver = RoomPhotoContentResolver(
            scopeKey = "viewer-test",
            resolveVideo = { it },
            videoPlayback = {
                val media = remember { MediaPlayback(ExoPlayer.Builder(rule.activity).build()) }
                DisposableEffect(media) { onDispose { media.player.release() } }
                media
            },
            resolve = { emptyMap() },
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    RoomView(room, onTap = taps::add, onChange = {})
                }
            }
        }
    }

    private fun checkViewerClearance(vararg controls: String) {
        val notice = bounds("room-status-line")
        assertTrue("notice obscures the date bar", notice.top >= bounds("photo-viewer-bar").bottom)
        for (tag in controls) {
            val control = bounds(tag)
            assertTrue("notice $notice must clear $tag $control", notice.bottom <= control.top)
        }
    }

    @Test
    fun aPhotoKeepsTheWholeScreenWhenItsBarsComeAndGo() {
        showViewer(video = false)
        val page = rule.onRoot().fetchSemanticsNode().boundsInRoot
        assertEquals(page, bounds("photo-viewer-stage"))
        rule.onNodeWithTag("photo-viewer-stage").performClick()
        rule.waitUntil { rule.onAllNodesWithTag("photo-viewer-bar").fetchSemanticsNodes().isEmpty() }
        assertEquals(page, bounds("photo-viewer-stage"))
    }

    @Test
    fun aVideoHasOnePlayKeyAndThePhotoOneWayBack() {
        showViewer(video = true)
        rule.onAllNodesWithContentDescription(KitWords.PLAY).assertCountEquals(1)
        rule.onNodeWithContentDescription(KitWords.BACK).performClick()
        rule.runOnIdle { assertEquals(listOf("close"), taps) }
    }

    @Test
    fun undoneClearsTheFilmstripAndInfoButton() {
        showViewer(video = false)
        checkViewerClearance("photo-viewer-strip", "photo-viewer-toolbar-pill", "viewer/verb/info")
        tap("viewer/verb/info")
    }

    @Test
    fun videoUndoClearsTheTransportFilmstripAndToolbar() {
        showViewer(video = true)
        checkViewerClearance("photo-video-transport", "photo-video-scrubber", "photo-viewer-strip", "viewer/verb/info")
        tap("status/undo")
    }

    @Test
    fun duplicateCropMessageLeavesTheEditorControlsReachable() {
        val crop = RoomPhotoCrop(
            selector_id = "edit/crop", aspect_milli = 750, crop_w_milli = 1000, crop_h_milli = 500,
            stage = RoomPhotoStage.ROOM_PHOTO_STAGE_CROP,
        )
        val straighten = RoomPhotoCrop(
            selector_id = "edit/straighten",
            slider = RoomPhotoSlider(label = "Straighten", value_label = "0°", least = -15, most = 15),
        )
        val ratio = RoomChoice(
            selector_id = "edit/ratio",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_SEGMENTED,
            options = listOf(RoomOption(id = "original", label = "Original"), RoomOption(id = "three-two", label = "3:2", selected = true)),
        )
        val tools = listOf("Rotate", "Flip", "Reset").map {
            RoomAction(selector_id = "edit/${it.lowercase()}", icon = if (it == "Rotate") "Refresh" else it, label = it, enabled = true)
        }
        val room = Room(
            kind = RoomKind.ROOM_KIND_EDITOR,
            key = "photos/photo/item-3/edit",
            hue_key = "photos",
            header_ = RoomHeader(title = "Edit photo"),
            status_line = RoomStatusLine(sentence = "This photo is in Trash. Restore it from Trash to keep it.", refused = true),
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(photo_crop = crop),
                    RoomBlock(choice = ratio),
                    RoomBlock(photo_crop = straighten),
                    RoomBlock(actions = RoomActions(actions = tools, keys = true)),
                    RoomBlock(prose = RoomProse(text = "This saves a new photo.")),
                ),
            ),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomView(room, onTap = taps::add, onChange = {}) } }
        val notice = bounds("room-status-line")
        val preview = bounds("edit/crop")
        assertTrue("notice $notice must fit in $preview", notice.top >= preview.top && notice.bottom <= preview.bottom)
        for (tag in listOf("edit/ratio", "edit/straighten", "edit/rotate", "edit/flip", "edit/reset")) {
            val control = bounds(tag)
            assertTrue("notice $notice obscures $tag $control", notice.bottom <= control.top || notice.top >= control.bottom)
        }
        tap("edit/flip")
    }
}
