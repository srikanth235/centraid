package org.centraid.android.kit

import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.lifecycle.Lifecycle
import androidx.media3.common.PlaybackException
import androidx.media3.exoplayer.ExoPlaybackException
import androidx.media3.exoplayer.ExoPlayer
import centraid.core.v1.ShellPreviewFile
import centraid.core.v1.ShellPreviewKind
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w320dp-h640dp-320dpi", sdk = [34])
class MediaPlaybackTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun anUnavailableAttachmentNeverPresentsAPlayer() {
        val file = ShellPreviewFile(
            path = File(rule.activity.cacheDir, "missing").path,
            name = "Recording.m4a",
            media_type = "audio/mp4",
            kind = ShellPreviewKind.SHELL_PREVIEW_KIND_AUDIO,
        )
        val door = DocumentPreviewDoor()
        rule.setContent { door.Host() }
        assertNotNull(runBlocking { door.show(file) }.failed)
        rule.onNodeWithTag("doc-preview").assertDoesNotExist()
    }

    @Test
    fun detailsClosesADirectPlayerWithItsOwnReply() {
        val file = ShellPreviewFile(
            path = File("../../crates/demo/assets/clip.mp4").absolutePath,
            name = "Movie.mp4",
            media_type = "video/mp4",
            kind = ShellPreviewKind.SHELL_PREVIEW_KIND_VIDEO,
            play_on_open = true,
        )
        val door = DocumentPreviewDoor()
        rule.setContent { CentraidTheme(dark = false) { door.Host() } }
        val shown = CoroutineScope(Dispatchers.Main).async { door.show(file) }
        rule.waitUntil { rule.onAllNodes(androidx.compose.ui.test.hasTestTag("doc-preview-details")).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithTag("doc-preview-details").assertIsDisplayed().performClick()
        rule.waitUntil {
            shadowOf(Looper.getMainLooper()).idle()
            shown.isCompleted
        }
        assertEquals(true, runBlocking { shown.await() }.preview_closed?.open_details)
        rule.onNodeWithTag("doc-preview").assertDoesNotExist()
    }

    @Test
    fun backgroundClosesOpenMediaAndDoesNotReopenLateRequests() {
        val file = ShellPreviewFile(
            path = File("../../crates/demo/assets/clip.mp4").absolutePath,
            name = "Movie.mp4",
            media_type = "video/mp4",
            kind = ShellPreviewKind.SHELL_PREVIEW_KIND_VIDEO,
        )
        val door = DocumentPreviewDoor()
        rule.setContent { CentraidTheme(dark = false) { door.Host() } }
        val shown = CoroutineScope(Dispatchers.Main).async { door.show(file) }
        rule.waitUntil(5_000) { rule.onAllNodes(androidx.compose.ui.test.hasTestTag("doc-preview")).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithTag("doc-preview").assertIsDisplayed()
        rule.onNodeWithTag("doc-preview-back").assertContentDescriptionEquals("Back")
        rule.onNodeWithTag("doc-preview-details").assertDoesNotExist()
        rule.runOnIdle { door.setBackground(true) }
        rule.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            shown.isCompleted
        }
        assertNotNull(runBlocking { shown.await() }.done)
        rule.runOnIdle { door.setBackground(false) }
        rule.onNodeWithTag("doc-preview").assertDoesNotExist()
        val late = rule.runOnIdle {
            CoroutineScope(Dispatchers.Main.immediate).async { door.show(file) }.also {
                door.setBackground(true)
                door.setBackground(false)
            }
        }
        rule.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            late.isCompleted
        }
        assertNotNull(runBlocking { late.await() }.done)
        rule.onNodeWithTag("doc-preview").assertDoesNotExist()
    }

    @Test
    fun audioHasItsOwnSeekLabelAndNoPictureOnANarrowScreen() {
        val media = rule.runOnUiThread { MediaPlayback(ExoPlayer.Builder(rule.activity).build()) }
        try {
            media.durationMs = 20_000L
            rule.setContent {
                CentraidTheme(dark = true) {
                    MediaTransport(media, "attachment-media", audioOnly = true)
                }
            }
            rule.onNodeWithTag("attachment-media-play").assertDoesNotExist()
            rule.onNodeWithTag("attachment-media-toggle").assertIsDisplayed().assertContentDescriptionEquals(KitWords.PLAY)
            rule.onNodeWithTag("attachment-media-scrubber")
                .assertContentDescriptionEquals(KitWords.AUDIO_POSITION)
                .performSemanticsAction(SemanticsActions.SetProgress) { it(0.75f) }
            rule.runOnIdle { assertEquals(15_000L, media.positionMs) }
        } finally {
            rule.runOnUiThread { media.player.release() }
        }
    }

    @Test
    fun playingAfterAPausedSeekToTheEndRewindsOnceButANearbySeekWins() {
        val media = rule.runOnUiThread { MediaPlayback(ExoPlayer.Builder(rule.activity).build()) }
        try {
            rule.runOnUiThread {
                media.durationMs = 20_000L
                media.seekTo(1f)
                assertFalse(media.player.playWhenReady)
                media.toggle()
                assertTrue(media.player.playWhenReady)
                assertEquals(0L, media.player.currentPosition)
                media.toggle()
                media.seekTo(1f)
                media.seekTo(.999f)
                media.toggle()
                assertTrue(media.player.playWhenReady)
                assertEquals(19_980L, media.player.currentPosition)
            }
        } finally {
            rule.runOnUiThread { media.player.release() }
        }
    }

    @Test
    fun aDirectFileTapPlaysOnceAndStaysPausedAfterBackgrounding() {
        lateinit var media: MediaPlayback
        val clip = silentWav()
        rule.setContent { media = rememberMediaPlayback(clip, playOnOpen = true) }
        awaitAudioTrack(rule.runOnIdle { media })
        rule.runOnIdle { assertTrue(media.player.playWhenReady) }
        rule.activityRule.scenario.moveToState(Lifecycle.State.STARTED)
        rule.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        rule.runOnIdle { assertFalse(media.player.playWhenReady) }
    }

    @Test
    fun playbackIsOptInStopsWhenLeavingAndIsReleasedOnDismissal() {
        val open = mutableStateOf(true)
        lateinit var media: MediaPlayback
        val clip = silentWav()
        rule.setContent {
            if (open.value) media = rememberMediaPlayback(clip)
        }
        awaitAudioTrack(rule.runOnIdle { media })
        rule.runOnIdle {
            assertFalse(media.player.playWhenReady)
            media.toggle()
            assertTrue(media.player.playWhenReady)
            media.toggle()
            assertFalse(media.player.playWhenReady)
            media.toggle()
        }
        rule.activityRule.scenario.moveToState(Lifecycle.State.STARTED)
        rule.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        rule.runOnIdle {
            assertFalse(media.player.playWhenReady)
            open.value = false
        }
        rule.runOnIdle { assertTrue(media.player.isReleased) }
    }

    @Test
    @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
    fun aSourceErrorStopsAutoplayAndCannotBeToggledOn() {
        val clip = silentWav()
        lateinit var media: MediaPlayback
        rule.setContent { media = rememberMediaPlayback(clip, playOnOpen = true) }
        awaitAudioTrack(rule.runOnIdle { media })
        rule.runOnIdle {
            assertTrue(media.player.playWhenReady)
            media.player.createMessage { _, _ ->
                throw ExoPlaybackException.createForSource(IOException("Read failed"), PlaybackException.ERROR_CODE_IO_UNSPECIFIED)
            }.send()
        }
        rule.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            media.failed
        }
        rule.runOnIdle {
            assertEquals(PlaybackException.ERROR_CODE_IO_UNSPECIFIED, media.player.playerError?.errorCode)
            assertFalse(media.player.playWhenReady)
            media.toggle()
            assertFalse(media.player.playWhenReady)
        }
    }

    private fun awaitAudioTrack(media: MediaPlayback) {
        rule.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            media.failed || media.hasVideo != null
        }
        rule.runOnIdle {
            assertFalse(media.failed)
            assertEquals(false, media.hasVideo)
        }
    }

    private fun silentWav(): String {
        val sampleRate = 8_000
        val bytesPerSecond = sampleRate * Short.SIZE_BYTES
        val wav = ByteBuffer.allocate(44 + bytesPerSecond).order(ByteOrder.LITTLE_ENDIAN)
            .put("RIFF".toByteArray()).putInt(36 + bytesPerSecond)
            .put("WAVEfmt ".toByteArray()).putInt(16)
            .putShort(1).putShort(1).putInt(sampleRate).putInt(bytesPerSecond)
            .putShort(Short.SIZE_BYTES.toShort()).putShort(Short.SIZE_BITS.toShort())
            .put("data".toByteArray()).putInt(bytesPerSecond)
        return File(rule.activity.cacheDir, "silence.wav").apply { writeBytes(wav.array()) }.absolutePath
    }
}
