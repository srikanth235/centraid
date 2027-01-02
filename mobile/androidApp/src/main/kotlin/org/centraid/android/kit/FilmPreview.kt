@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.view.TextureView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.media3.common.AudioAttributes
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.VideoFrameProcessor
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.Renderer
import androidx.media3.exoplayer.SeekParameters
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.exoplayer.video.MediaCodecVideoRenderer
import androidx.media3.exoplayer.video.PlaybackVideoGraphWrapper
import androidx.media3.exoplayer.video.VideoFrameReleaseControl
import androidx.media3.exoplayer.video.VideoRendererEventListener
import centraid.core.v1.RoomVideoCut
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val MOST_EDGE = 1600

/** The video being edited, opened once and shown by the stage and by the filmstrip under it. */
@Stable
internal class FilmPreview(private val context: Context) {
    var facts by mutableStateOf<FilmFacts?>(null)
        private set
    var player by mutableStateOf<ExoPlayer?>(null)
        private set
    var playing by mutableStateOf(false)
        private set

    /** The frame on the stage, in milliseconds of the original. */
    var positionMs by mutableLongStateOf(0)
        private set
    var frames by mutableStateOf(emptyList<Bitmap>())
        private set

    private var uri: Uri? = null
    private var effect: FilmColours? = null
    private var colours = PhotoColours.NONE
    private var kept = 0L..0L
    private var muted = false
    private var wanted: Long? = null
    private var seeking = false

    private val frameMs: Long get() = max(1, (facts?.frameUs ?: 0) / 1000)

    /** Where the last kept frame starts. */
    private val lastFrame: Long get() = max(kept.first, kept.last - frameMs)

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            playing = player.playWhenReady && player.playbackState != Player.STATE_ENDED
            if (player.playbackState == Player.STATE_READY && seeking) {
                seeking = false
                seek()
            }
        }
    }

    suspend fun open(at: Uri): FilmFacts? {
        close()
        val found = withContext(Dispatchers.IO) { FilmFacts.read(context, at) } ?: return null
        uri = at
        facts = found
        kept = 0..found.lengthMs
        prepare()
        return found
    }

    fun close() {
        release()
        uri = null
        facts = null
        effect = null
        frames = emptyList()
        positionMs = 0
        wanted = null
    }

    private fun release() {
        player?.removeListener(listener)
        player?.release()
        player = null
        playing = false
        seeking = false
    }

    private fun prepare() {
        val uri = uri ?: return
        val facts = facts ?: return
        release()
        val effect = effect
        val made = ExoPlayer.Builder(context, FilmRenderers(context))
            .setAudioAttributes(AudioAttributes.DEFAULT, true)
            .setHandleAudioBecomingNoisy(true)
            .setSeekParameters(SeekParameters.EXACT)
            .build()
        if (effect != null) {
            made.setVideoEffects(listOf(FilmPlacement(PhotoEditPlan(), small(facts.upright)), effect))
        }
        made.addListener(listener)
        made.volume = if (muted) 0f else 1f
        made.setMediaSource(
            ProgressiveMediaSource.Factory(DefaultDataSource.Factory(context)).createMediaSource(MediaItem.fromUri(uri)),
            positionMs,
        )
        made.prepare()
        player = made
    }

    /** Plays only what the new video keeps. */
    fun keep(cut: RoomVideoCut) {
        val facts = facts ?: return
        muted = !cut.keep_sound
        player?.volume = if (muted) 0f else 1f
        val end = if (cut.end_ms == 0L) facts.lengthMs else cut.end_ms
        val next = cut.start_ms..max(cut.start_ms, end)
        if (next == kept) return
        kept = next
        if (positionMs !in kept) show(if (positionMs < kept.first) kept.first else lastFrame)
    }

    fun toggle() {
        val player = player ?: return
        if (playing) return pause()
        if (positionMs < kept.first || positionMs >= lastFrame) show(kept.first)
        player.play()
    }

    fun pause() {
        player?.pause()
    }

    /** The frame at [ms], still. */
    fun show(ms: Long) {
        pause()
        positionMs = ms
        wanted = ms
        seek()
    }

    /** The last frame of a video that ends at [end]. */
    fun showBefore(end: Long) = show(max(0, end - frameMs))

    private fun seek() {
        val player = player ?: return
        val next = wanted ?: return
        if (seeking) return
        seeking = true
        wanted = null
        player.seekTo(next)
    }

    /** Follows the picture while it plays, and stops it where the kept part ends. */
    suspend fun follow() {
        while (playing) {
            withFrameNanos { }
            val now = player?.currentPosition ?: return
            if (seeking) continue
            positionMs = now.coerceIn(kept)
            if (now >= kept.last) {
                show(lastFrame)
                return
            }
        }
    }

    /** A video keeps its own pictures until their colours change; from then on the photo's steps draw them. */
    fun colour(next: PhotoColours) {
        if (next === colours) return
        colours = next
        val effect = effect
        if (effect != null) {
            effect.colours = next
            if (!playing) player?.setVideoEffects(VideoFrameProcessor.REDRAW)
        } else if (!next.unchanged) {
            this.effect = FilmColours(next)
            prepare()
        }
    }

    /** [count] frames for the strip, from whichever full frames lie near. */
    suspend fun fill(count: Int, edge: Int) {
        val uri = uri ?: return
        val facts = facts ?: return
        if (count <= 0 || frames.size == count) return
        val times = List(count) { (facts.lengthMs * 1000 * (it + 0.5) / count).toLong() }
        frames = withContext(Dispatchers.IO) { filmFrames(context, uri, times, edge) }
    }

    private fun small(upright: PhotoSize): PhotoSize {
        val scale = min(1f, MOST_EDGE.toFloat() / max(upright.width, upright.height))
        return PhotoSize(max(2, (upright.width * scale).roundToInt()), max(2, (upright.height * scale).roundToInt()))
    }
}

/** The player's own video drawing, able to draw a still frame again, with a high range brought down as on saving. */
private class FilmRenderers(context: Context) : DefaultRenderersFactory(context) {
    override fun buildVideoRenderers(
        context: Context,
        extensionRendererMode: Int,
        mediaCodecSelector: MediaCodecSelector,
        enableDecoderFallback: Boolean,
        eventHandler: Handler,
        eventListener: VideoRendererEventListener,
        allowedVideoJoiningTimeMs: Long,
        out: ArrayList<Renderer>,
    ) {
        val builder = MediaCodecVideoRenderer.Builder(context)
            .setMediaCodecSelector(mediaCodecSelector)
            .setAllowedJoiningTimeMs(allowedVideoJoiningTimeMs)
            .setEnableDecoderFallback(enableDecoderFallback)
            .setEventHandler(eventHandler)
            .setEventListener(eventListener)
        out.add(FilmRenderer(builder))
    }
}

private class FilmRenderer(builder: Builder) : MediaCodecVideoRenderer(builder) {
    override fun createPlaybackVideoGraphWrapper(
        context: Context,
        videoFrameReleaseControl: VideoFrameReleaseControl,
    ): PlaybackVideoGraphWrapper = PlaybackVideoGraphWrapper.Builder(context, videoFrameReleaseControl)
        .setClock(clock)
        .setEnableReplayableCache(true)
        .build()
        .apply { setRequestOpenGlToneMapping(true) }
}

internal val LocalFilmPreview = staticCompositionLocalOf<FilmPreview?> { null }

@Composable
internal fun rememberFilmPreview(): FilmPreview {
    val context = LocalContext.current
    val film = remember(context) { FilmPreview(context.applicationContext) }
    DisposableEffect(film) { onDispose { film.close() } }
    LaunchedEffect(film, film.playing) { film.follow() }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { film.pause() }
    return film
}

/** The playing picture, filling the space it is given; clear until its first frame is drawn. */
@Composable
internal fun FilmSurface(player: ExoPlayer, modifier: Modifier = Modifier) {
    AndroidView(
        factory = { TextureView(it).apply { isOpaque = false } },
        update = { player.setVideoTextureView(it) },
        onRelease = { player.clearVideoTextureView(it) },
        modifier = modifier,
    )
}
