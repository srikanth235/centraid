package org.centraid.android.kit

import android.content.Context
import android.net.Uri
import android.view.TextureView
import androidx.annotation.OptIn
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import centraid.core.v1.ContentSource
import centraid.core.v1.ContentUrl
import centraid.core.v1.RoomLivePhoto
import java.io.File
import java.io.FileInputStream
import kotlin.math.max
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.centraid.android.session.LibraryRoll

/** The clip's own file, or its part of a motion photo's file. */
internal data class LivePhotoClip(val uri: Uri, val start: Long = 0L, val length: Long = C.LENGTH_UNSET.toLong()) {
    companion object {
        suspend fun of(context: Context, place: ContentUrl): LivePhotoClip? = withContext(Dispatchers.IO) {
            when (place.source) {
                ContentSource.CONTENT_SOURCE_STORE ->
                    File(place.path.orEmpty()).takeIf { it.isAbsolute && it.isFile }?.let { LivePhotoClip(Uri.fromFile(it)) }
                ContentSource.CONTENT_SOURCE_OS_LIBRARY -> LibraryRoll.uriOf(place.os_ref)?.let { uri ->
                    runCatching {
                        context.contentResolver.openFileDescriptor(uri, "r")?.use { file ->
                            FileInputStream(file.fileDescriptor).use { LibraryRoll.motionRangeInChannel(it.channel) }
                        }
                    }.getOrNull()?.let { LivePhotoClip(uri, it.startOffset, it.length) }
                }
                else -> null
            }
        }
    }
}

/** The moving part of a Live Photo: once on opening, again on Play, and for as long as the photo is held. */
@OptIn(UnstableApi::class)
@Stable
internal class LivePhotoPlayback(val player: ExoPlayer) : Player.Listener {
    /** Set while the clip covers the still. */
    var moving by mutableStateOf(false)
        private set
    var ready by mutableStateOf(false)
        private set
    var shape by mutableStateOf(0f)
        private set
    private var played = 0
    private var held = false
    private var asked = false

    /** Plays once each time the count is higher than the last one shown. */
    fun show(plays: Int) {
        val again = plays > played
        played = plays
        if (again) start()
    }

    /** Without sound the clip leaves the member's music playing. */
    fun setSound(on: Boolean) {
        player.volume = if (on) 1f else 0f
        player.setAudioAttributes(AudioAttributes.DEFAULT, on)
    }

    fun hold(on: Boolean) {
        if (on == held) return
        held = on
        if (on) start() else still()
    }

    fun still() {
        asked = false
        moving = false
        player.pause()
    }

    private fun start() {
        asked = !ready
        if (asked) return
        player.seekTo(0)
        player.play()
        moving = true
    }

    override fun onPlaybackStateChanged(state: Int) {
        if (state == Player.STATE_READY && !ready) {
            ready = true
            if (asked) start()
        }
        if (state == Player.STATE_ENDED && !held) still()
    }

    override fun onVideoSizeChanged(size: VideoSize) {
        if (size.height > 0) shape = size.width * size.pixelWidthHeightRatio / size.height
    }
}

@OptIn(UnstableApi::class)
@Composable
internal fun rememberLivePhoto(live: RoomLivePhoto?, photo: String, place: suspend (String) -> ContentUrl?): LivePhotoPlayback? {
    val context = LocalContext.current
    val ref = live?.motion_ref.orEmpty()
    var clip by remember(photo, ref) { mutableStateOf<LivePhotoClip?>(null) }
    LaunchedEffect(photo, ref) { if (ref.isNotEmpty()) clip = place(ref)?.let { LivePhotoClip.of(context, it) } }
    val found = clip ?: return null
    val playback = remember(context, photo, found) { LivePhotoPlayback(ExoPlayer.Builder(context).build()) }
    DisposableEffect(playback) {
        val files = ResolvingDataSource.Factory(DefaultDataSource.Factory(context)) { asked ->
            when {
                found.start == 0L -> asked
                asked.length != C.LENGTH_UNSET.toLong() -> asked.subrange(found.start, asked.length)
                else -> asked.subrange(found.start, found.length - asked.position)
            }
        }
        playback.player.addListener(playback)
        playback.player.setMediaSource(ProgressiveMediaSource.Factory(files).createMediaSource(MediaItem.fromUri(found.uri)))
        playback.player.prepare()
        onDispose {
            playback.player.removeListener(playback)
            playback.player.release()
        }
    }
    val sound = live?.sound_on == true
    LaunchedEffect(playback, sound) { playback.setSound(sound) }
    val plays = live?.plays ?: 0
    LaunchedEffect(playback, plays) { playback.show(plays) }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { playback.still() }
    return playback
}

/** The clip over its still, filling the same place. */
@Composable
internal fun LivePhotoStage(playback: LivePhotoPlayback, modifier: Modifier = Modifier) {
    val seen by animateFloatAsState(if (playback.moving) 1f else 0f, motion(tween(150)), label = "live-photo")
    Box(modifier.clipToBounds()) {
        AndroidView(
            factory = { TextureView(it).also(playback.player::setVideoTextureView) },
            onRelease = playback.player::clearVideoTextureView,
            modifier = Modifier.fillMaxSize().graphicsLayer {
                alpha = seen
                val place = if (size.height > 0f) size.width / size.height else 0f
                if (playback.shape > 0f && place > 0f) {
                    scaleX = max(1f, playback.shape / place)
                    scaleY = max(1f, place / playback.shape)
                }
            },
        )
    }
}

/** Plays while held. It takes the whole touch, so that letting go is not also a tap. */
internal fun Modifier.holdToPlay(playback: LivePhotoPlayback): Modifier = pointerInput(playback) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        awaitLongPressOrCancellation(down.id) ?: return@awaitEachGesture
        playback.hold(true)
        try {
            do {
                val event = awaitPointerEvent()
                event.changes.forEach { it.consume() }
            } while (event.changes.any { it.pressed })
        } finally {
            playback.hold(false)
        }
    }
}

/** The mark over the photo, which also plays it, and the sound key. */
@Composable
internal fun LivePhotoBar(live: RoomLivePhoto, ready: Boolean, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier.fillMaxWidth().padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val play = live.play?.takeIf { ready }
        Box(
            Modifier
                .heightIn(min = KitGeometry.HEADER_KEY)
                .then(
                    if (play == null) {
                        Modifier.testTag("photo-viewer-live")
                    } else {
                        Modifier
                            .clickable(role = Role.Button) { onTap(play.selector_id) }
                            .semantics { contentDescription = play.label }
                            .testTag(play.selector_id)
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                Modifier.bandGround(CircleShape).heightIn(min = 32.dp).padding(start = 9.dp, end = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                CentraidIcon(live.badge_icon, tint = Surface.ink, size = 18.dp)
                KitText(live.badge, KitType.Meta, Surface.ink)
            }
        }
        Spacer(Modifier.weight(1f))
        live.sound?.takeIf { ready }?.let { sound ->
            Box(
                Modifier
                    .size(KitGeometry.HEADER_KEY)
                    .bandGround(CircleShape)
                    .clickable(role = Role.Button) { onTap(sound.selector_id) }
                    .semantics {
                        contentDescription = sound.label
                        selected = live.sound_on
                    }
                    .testTag(sound.selector_id),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(sound.icon, tint = Surface.ink, size = 18.dp)
            }
        }
    }
}
