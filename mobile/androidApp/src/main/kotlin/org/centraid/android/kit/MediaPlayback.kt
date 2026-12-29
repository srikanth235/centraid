package org.centraid.android.kit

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
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.ui.PlayerView
import org.centraid.android.theme.centraidColor
import java.io.File
import kotlinx.coroutines.delay

internal class MediaPlayback(val player: ExoPlayer) {
    var playing by mutableStateOf(false)
        private set
    var failed by mutableStateOf(false)
        private set
    var hasVideo by mutableStateOf<Boolean?>(null)
        private set
    var positionMs by mutableLongStateOf(0L)
    var durationMs by mutableLongStateOf(0L)
    private var soughtToEnd = false

    fun toggle() {
        if (failed) return
        val replay = soughtToEnd || player.playbackState == Player.STATE_ENDED
        if (player.playWhenReady && !replay) {
            player.pause()
        } else {
            if (replay) {
                soughtToEnd = false
                player.seekTo(0)
                positionMs = 0L
            }
            player.play()
        }
    }

    fun seekTo(fraction: Float) {
        if (durationMs <= 0L) return
        val target = (durationMs * fraction.coerceIn(0f, 1f)).toLong()
        soughtToEnd = fraction >= 1f
        player.seekTo(target)
        positionMs = target
    }

    fun sync() {
        val tracks = player.currentTracks
        val video = tracks.isTypeSelected(C.TRACK_TYPE_VIDEO)
        val audio = tracks.isTypeSelected(C.TRACK_TYPE_AUDIO)
        if (video || audio) hasVideo = video
        failed = player.playerError != null || (player.playbackState == Player.STATE_READY &&
            !video && (!audio || tracks.containsType(C.TRACK_TYPE_VIDEO)))
        if (failed && player.playWhenReady) player.pause()
        playing = player.playWhenReady && player.playbackState != Player.STATE_ENDED
        updatePosition()
    }

    fun updatePosition() {
        positionMs = player.currentPosition.coerceAtLeast(0L)
        durationMs = player.duration.takeIf { it != C.TIME_UNSET }?.coerceAtLeast(0L) ?: 0L
    }
}

internal fun mediaProgress(positionMs: Long, durationMs: Long): Float =
    if (durationMs <= 0L) 0f else (positionMs.toFloat() / durationMs).coerceIn(0f, 1f)

@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
@Composable
internal fun rememberMediaPlayback(path: String, playOnOpen: Boolean = false): MediaPlayback {
    val context = LocalContext.current
    val state = remember(context, path) {
        MediaPlayback(
            ExoPlayer.Builder(context)
                .setAudioAttributes(AudioAttributes.DEFAULT, true)
                .setHandleAudioBecomingNoisy(true)
                .build(),
        )
    }
    DisposableEffect(state) {
        val listener = object : Player.Listener {
            override fun onEvents(player: Player, events: Player.Events) = state.sync()
        }
        val uri = if (path.startsWith("content://")) Uri.parse(path) else Uri.fromFile(File(path))
        val source = ProgressiveMediaSource.Factory(DefaultDataSource.Factory(context))
            .createMediaSource(MediaItem.fromUri(uri))
        state.player.addListener(listener)
        state.player.setMediaSource(source)
        state.player.prepare()
        if (playOnOpen) state.player.play()
        onDispose {
            state.player.removeListener(listener)
            state.player.release()
        }
    }
    LaunchedEffect(state, state.playing) {
        while (state.playing) {
            state.updatePosition()
            delay(PROGRESS_TICK_MS)
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { state.player.pause() }
    return state
}

@Composable
internal fun VideoStage(media: MediaPlayback, prefix: String) {
    if (media.failed) {
        KitText(
            KitWords.VIEWER_UNREADABLE,
            KitType.Row,
            Color.White,
            Modifier.padding(KitGeometry.GUTTER).testTag("$prefix-error"),
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
        return
    }
    Box(Modifier.fillMaxSize()) {
        AndroidView(
            factory = { PlayerView(it).apply { useController = false } },
            update = { it.player = media.player },
            onRelease = { it.player = null },
            modifier = Modifier.fillMaxSize(),
        )
        if (!media.playing) PlayKey("$prefix-play", Modifier.align(Alignment.Center)) { media.toggle() }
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

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
internal fun MediaTransport(media: MediaPlayback, prefix: String, audioOnly: Boolean = false, modifier: Modifier = Modifier) {
    var dragging by remember(media) { mutableStateOf<Float?>(null) }
    val progress = dragging ?: mediaProgress(media.positionMs, media.durationMs)
    val shownMs = dragging?.let { (media.durationMs * it).toLong() } ?: media.positionMs
    val clock = "${MediaClock.clock(shownMs / 1000L)} / ${MediaClock.clock(media.durationMs / 1000L)}"
    val fill = Surface.ink
    val rail = Surface.meta
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .testTag("$prefix-transport"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            Modifier
                .size(48.dp)
                .clip(CircleShape)
                .clickable(role = Role.Button) { media.toggle() }
                .semantics { contentDescription = if (media.playing) KitWords.PAUSE else KitWords.PLAY }
                .testTag("$prefix-toggle"),
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(if (media.playing) "Pause" else "Play", tint = Surface.ink, size = 20.dp)
        }
        Slider(
            value = progress,
            onValueChange = { dragging = it },
            onValueChangeFinished = {
                dragging?.let(media::seekTo)
                dragging = null
            },
            enabled = media.durationMs > 0L,
            // Both drawings share the slider's 16 dp lane. Material places a smaller
            // thumb at the top of its slot while centering a short track.
            thumb = {
                Canvas(Modifier.size(width = 12.dp, height = scrubberHeight).testTag("$prefix-thumb")) {
                    drawCircle(fill, radius = size.width / 2f)
                }
            },
            track = {
                Canvas(Modifier.fillMaxWidth().height(scrubberHeight).testTag("$prefix-rail")) {
                    val y = center.y
                    val stroke = 2.dp.toPx()
                    drawLine(rail, Offset(0f, y), Offset(size.width, y), stroke, StrokeCap.Round)
                    drawLine(fill, Offset(0f, y), Offset(size.width * progress, y), stroke, StrokeCap.Round)
                }
            },
            modifier = Modifier
                .weight(1f)
                .semantics {
                    contentDescription = if (audioOnly) KitWords.AUDIO_POSITION else KitWords.VIDEO_POSITION
                    stateDescription = clock
                }
                .testTag("$prefix-scrubber"),
        )
        KitText(clock, KitType.Meta, Surface.meta, maxLines = 1)
    }
}

private val scrubberHeight = 16.dp
private const val PROGRESS_TICK_MS = 250L
