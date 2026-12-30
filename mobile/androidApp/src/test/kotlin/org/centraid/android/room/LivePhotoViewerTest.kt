package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.media3.exoplayer.ExoPlayer
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomLivePhoto
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomThumb
import org.centraid.android.kit.LivePhotoPlayback
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
class LivePhotoViewerTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val taps = mutableListOf<String>()
    private val asked = mutableListOf<String>()

    private fun show(live: RoomLivePhoto, slideshow: Boolean = false) {
        val viewer = RoomPhotoViewer(
            title = "Saturday 31 October", owns_chrome = true, tile_selector_id = "tile", close_selector_id = "close", count = 1,
            current = RoomMedia(thumb = RoomThumb(ref = "waves", alt = "Waves"), aspect_milli = 750), live = live, slideshow = slideshow,
        )
        val resolver = RoomPhotoContentResolver(
            scopeKey = "live",
            livePhotoPlace = {
                asked += it
                null
            },
            resolve = { emptyMap() },
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    RoomBlockView(RoomBlock(photo_grid = RoomPhotoGrid(viewer = viewer)), onTap = taps::add, onChange = {})
                }
            }
        }
        rule.waitForIdle()
    }

    @Test
    fun aClipThatIsNotHereSaysSoAndOffersToGetIt() {
        show(
            RoomLivePhoto(
                badge = "Live", badge_icon = "LivePhoto", note = "The moving part isn’t on this phone yet.",
                get_ = RoomAction(selector_id = "live/get", label = "Get it", enabled = true),
            ),
        )
        rule.onNodeWithText("Live").assertIsDisplayed()
        rule.onNodeWithText("The moving part isn’t on this phone yet.").assertIsDisplayed()
        rule.onNodeWithTag("live/get").performClick()
        assertEquals(listOf("live/get"), taps)
        assertTrue(asked.isEmpty())
    }

    @Test
    fun aClipThatCannotBeReadOffersNoKeysForIt() {
        show(
            RoomLivePhoto(
                badge = "Live", badge_icon = "LivePhoto", motion_ref = "clip", plays = 1, hold_hint = "Hold",
                play = RoomAction(selector_id = "live/play", label = "Play", enabled = true),
                sound = RoomAction(selector_id = "live/sound", label = "Sound", icon = "VolumeOff", enabled = true),
            ),
        )
        assertEquals(listOf("clip"), asked)
        rule.onAllNodesWithTag("live/play").assertCountEquals(0)
        rule.onAllNodesWithTag("live/sound").assertCountEquals(0)
    }

    @Test
    fun aSlideshowShowsTheStill() {
        show(RoomLivePhoto(badge = "Live", motion_ref = "clip", plays = 1), slideshow = true)
        assertTrue(asked.isEmpty())
        rule.onAllNodesWithTag("photo-viewer-live").assertCountEquals(0)
    }

    @Test
    fun itPlaysOnceForEachNewCountAndWhileHeld() {
        rule.runOnUiThread {
            val live = LivePhotoPlayback(ExoPlayer.Builder(rule.activity).build())
            live.show(1)
            assertFalse(live.moving)
            live.onPlaybackStateChanged(ExoPlayer.STATE_READY)
            assertTrue(live.moving)
            live.onPlaybackStateChanged(ExoPlayer.STATE_ENDED)
            assertFalse(live.moving)
            live.show(1)
            assertFalse(live.moving)
            live.show(2)
            assertTrue(live.moving)
            live.still()
            live.hold(true)
            live.onPlaybackStateChanged(ExoPlayer.STATE_ENDED)
            assertTrue(live.moving)
            live.hold(false)
            assertFalse(live.moving)
            live.player.release()
        }
    }
}
