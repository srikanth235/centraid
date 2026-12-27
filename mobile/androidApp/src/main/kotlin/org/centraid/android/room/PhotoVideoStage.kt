package org.centraid.android.room

import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Slider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.MediaClock
import org.centraid.android.kit.Surface
import org.centraid.android.theme.centraidColor
import org.centraid.design.KitWords
import java.io.File
import kotlinx.coroutines.delay

internal class PhotoVideoState(val player: ExoPlayer) {
    var playing by mutableStateOf(false)
    var positionMs by mutableLongStateOf(0L)
    var durationMs by mutableLongStateOf(0L)

    fun toggle() {
        if (playing) {
            player.pause()
        } else {
            if (player.playbackState == Player.STATE_ENDED) player.seekTo(0)
            player.play()
        }
    }

    fun seekTo(fraction: Float) {
        if (durationMs <= 0L) return
        val target = (durationMs * fraction.coerceIn(0f, 1f)).toLong()
        player.seekTo(target)
        positionMs = target
    }

    fun sync() {
        positionMs = player.currentPosition.coerceAtLeast(0L)
        durationMs = player.duration.takeIf { it != C.TIME_UNSET }?.coerceAtLeast(0L) ?: 0L
    }
}

internal fun videoProgress(positionMs: Long, durationMs: Long): Float =
    if (durationMs <= 0L) 0f else (positionMs.toFloat() / durationMs).coerceIn(0f, 1f)

@Composable
internal fun rememberPhotoVideo(path: String): PhotoVideoState {
    val context = LocalContext.current
    val state = remember(path) {
        val player = ExoPlayer.Builder(context).build().apply {
            setMediaItem(MediaItem.fromUri(if (path.startsWith("content://")) Uri.parse(path) else Uri.fromFile(File(path))))
            prepare()
        }
        PhotoVideoState(player)
    }
    DisposableEffect(state) {
        val listener = object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                state.playing = isPlaying
                state.sync()
            }

            override fun onPlaybackStateChanged(playbackState: Int) = state.sync()
        }
        state.player.addListener(listener)
        onDispose {
            state.player.removeListener(listener)
            state.player.release()
        }
    }
    LaunchedEffect(state, state.playing) {
        while (state.playing) {
            state.sync()
            delay(PROGRESS_TICK_MS)
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { state.player.pause() }
    return state
}

@Composable
internal fun PhotoVideoStage(video: PhotoVideoState) {
    Box(Modifier.fillMaxSize()) {
        AndroidView(
            factory = { PlayerView(it).apply { useController = false } },
            update = { it.player = video.player },
            modifier = Modifier.fillMaxSize(),
        )
        if (!video.playing) PlayKey("photo-video-play", Modifier.align(Alignment.Center)) { video.toggle() }
    }
}

@Composable
internal fun PlayKey(tag: String, modifier: Modifier = Modifier, onPlay: () -> Unit) {
    Box(
        modifier
            .size(64.dp)
            .clip(CircleShape)
            .background(centraidColor("stage").copy(alpha = 0.5f))
            .clickable(role = Role.Button, onClick = onPlay)
            .semantics { contentDescription = KitWords.PLAY }
            .testTag(tag),
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon("Play", tint = Color.White, size = 28.dp)
    }
}

/** The foot of a video: the play or pause key, the scrubber and "0:25 / 1:00". */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
internal fun PhotoVideoTransport(video: PhotoVideoState, modifier: Modifier = Modifier) {
    var dragging by remember(video) { mutableStateOf<Float?>(null) }
    val progress = dragging ?: videoProgress(video.positionMs, video.durationMs)
    val shownMs = dragging?.let { (video.durationMs * it).toLong() } ?: video.positionMs
    val clock = "${MediaClock.clock(shownMs / 1000L)} / ${MediaClock.clock(video.durationMs / 1000L)}"
    val fill = Surface.ink
    val rail = Surface.border
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .testTag("photo-video-transport"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            Modifier
                .size(44.dp)
                .clip(CircleShape)
                .clickable(role = Role.Button) { video.toggle() }
                .semantics { contentDescription = if (video.playing) KitWords.PAUSE else KitWords.PLAY }
                .testTag("photo-video-toggle"),
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(if (video.playing) "Pause" else "Play", tint = Surface.ink, size = 20.dp)
        }
        Slider(
            value = progress,
            onValueChange = { dragging = it },
            onValueChangeFinished = {
                dragging?.let(video::seekTo)
                dragging = null
            },
            enabled = video.durationMs > 0L,
            // Both drawings share the slider's 16 dp lane. Material places a smaller
            // thumb at the top of its slot while centering a short track.
            thumb = {
                Canvas(Modifier.size(width = 12.dp, height = scrubberHeight).testTag("photo-video-thumb")) {
                    drawCircle(fill, radius = size.width / 2f)
                }
            },
            track = {
                Canvas(Modifier.fillMaxWidth().height(scrubberHeight).testTag("photo-video-rail")) {
                    val y = center.y
                    val stroke = 2.dp.toPx()
                    drawLine(rail, Offset(0f, y), Offset(size.width, y), stroke, StrokeCap.Round)
                    drawLine(fill, Offset(0f, y), Offset(size.width * progress, y), stroke, StrokeCap.Round)
                }
            },
            modifier = Modifier
                .weight(1f)
                .semantics {
                    contentDescription = KitWords.VIDEO_POSITION
                    stateDescription = clock
                }
                .testTag("photo-video-scrubber"),
        )
        KitText(clock, KitType.Meta, Surface.meta, maxLines = 1)
    }
}

private val scrubberHeight = 16.dp
private const val PROGRESS_TICK_MS = 250L
