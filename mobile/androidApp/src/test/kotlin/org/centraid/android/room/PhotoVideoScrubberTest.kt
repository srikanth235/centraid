package org.centraid.android.room

import org.centraid.android.kit.MediaPlayback
import org.centraid.android.kit.MediaTransport
import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performSemanticsAction
import androidx.media3.exoplayer.ExoPlayer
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
@Config(qualifiers = "w411dp-h731dp-420dpi", sdk = [34])
class PhotoVideoScrubberTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun theThumbStaysCenteredOnTheRailThroughAccessibleSeeks() {
        val video = rule.runOnUiThread { MediaPlayback(ExoPlayer.Builder(rule.activity).build()) }
        try {
            video.durationMs = 3_000L
            rule.setContent {
                CentraidTheme(dark = false) {
                    MediaTransport(video, "photo-video")
                }
            }
            val slider = rule.onNodeWithTag("photo-video-scrubber")
            for (fraction in listOf(0.5f, 1f, 0f)) {
                slider.performSemanticsAction(SemanticsActions.SetProgress) { it(fraction) }
                rule.runOnIdle { assertEquals((3_000 * fraction).toLong(), video.positionMs) }
                fun centerPart(name: String) = rule.onNodeWithTag(name, useUnmergedTree = true)
                    .fetchSemanticsNode().boundsInRoot
                val rail = centerPart("photo-video-rail")
                val thumb = centerPart("photo-video-thumb")
                assertEquals(rail.center.y, thumb.center.y, 0.5f)
                assertEquals(rail.left + rail.width * fraction, thumb.center.x, 1f)
            }
        } finally {
            rule.runOnUiThread { video.player.release() }
        }
    }
}
