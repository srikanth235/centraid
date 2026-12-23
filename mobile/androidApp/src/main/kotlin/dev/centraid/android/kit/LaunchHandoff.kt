package dev.centraid.android.kit

import android.os.SystemClock
import androidx.compose.material3.Text
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import dev.centraid.design.KitWords
import java.io.File
import kotlinx.coroutines.delay
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * THE LAUNCH HAND-OFF (#1273). The system splash ends on the assembled mark, centred on the page
 * colour; while the core opens this draws that same mark in that same place, and the moment the
 * first screen is up it glides up and shrinks into that screen's lockup mark (Welcome's, or the
 * Home lockup's tile), the page colour fading away under it: no cut. It plays only on a cold open
 * and never holds the screen for animation; a long open turns the mark into the loader with words.
 */
@Stable
internal class LaunchHandoff(playing: Boolean) {
    var playing: Boolean by mutableStateOf(playing)
        private set

    /** The lockup mark the first screen drew, in the root's coordinates; null until one reports. */
    var target: Rect? by mutableStateOf(null)
        private set

    /** True while the target mark must stay unseen, the overlay standing in for it. */
    val hidesTarget: Boolean get() = playing

    /** When this launch's overlay began waiting. */
    val began: Long = SystemClock.elapsedRealtime()

    fun report(bounds: Rect) {
        target = bounds
    }

    fun finish() {
        playing = false
    }
}

/** What the launch shows while the vault opens, decided from plain values. */
internal object VaultLoading {
    enum class Stage { Mark, Loader, Still }

    const val LOADER_AFTER_MS: Long = 1000
    const val STILL_AFTER_MS: Long = 10_000

    /** Whether this process found a vault before it first opened one. */
    var hadVault: Boolean? = null

    fun stage(afterMs: Long): Stage = when {
        afterMs >= STILL_AFTER_MS -> Stage.Still
        afterMs >= LOADER_AFTER_MS -> Stage.Loader
        else -> Stage.Mark
    }

    /** The wait ends only on a drawn screen or one that names a problem, never on the clock. */
    fun ended(drawn: Boolean, problem: Boolean): Boolean = drawn || problem

    fun title(hadVault: Boolean): String =
        if (hadVault) KitWords.VAULT_OPENING_TITLE else KitWords.VAULT_SETTING_UP_TITLE

    /** One directory per vault under [shelf]. */
    fun hasVault(shelf: File): Boolean =
        shelf.listFiles().orEmpty().any { File(it, "vault.db").exists() }
}

internal val LocalLaunchHandoff = compositionLocalOf { LaunchHandoff(playing = false) }

/**
 * Marks a screen's lockup mark as where the launch mark lands. With [hidden] the mark is unseen
 * until the overlay arrives (Welcome's, which the overlay becomes); without it the mark stays as it
 * is (the Home lockup's tile, which the overlay melts into).
 */
@Composable
internal fun Modifier.launchTarget(hidden: Boolean): Modifier {
    val handoff = LocalLaunchHandoff.current
    return this
        .onGloballyPositioned { if (handoff.playing) handoff.report(it.boundsInRoot()) }
        .alpha(if (hidden && handoff.hidesTarget) 0f else 1f)
}

/**
 * THE OVERLAY: the launch mark and the page colour over the first screen, [ready] once the core has
 * opened and the screen is composing. The mark reaches its place on the bare page and only then does
 * the page uncover, so it never crosses the title; both take [CourtyardTiming.HANDOFF_MS], a plain
 * change under reduced motion.
 */
@Composable
internal fun LaunchOverlay(handoff: LaunchHandoff, ready: Boolean, hadVault: Boolean) {
    if (!handoff.playing) return
    var stage by remember { mutableStateOf(VaultLoading.Stage.Mark) }
    LaunchedEffect(ready) {
        if (ready) return@LaunchedEffect
        for (moment in listOf(VaultLoading.LOADER_AFTER_MS, VaultLoading.STILL_AFTER_MS)) {
            delay(moment - (SystemClock.elapsedRealtime() - handoff.began))
            stage = VaultLoading.stage(moment)
        }
    }
    val reduced = rememberReducedMotion()
    val glide = remember { Animatable(0f) }
    val spec = motion(tween<Float>(CourtyardTiming.HANDOFF_MS, easing = LinearEasing))
    LaunchedEffect(ready) {
        if (!ready) return@LaunchedEffect
        withTimeoutOrNull(TARGET_WAIT_MS) { snapshotFlow { handoff.target }.first { it != null } }
        glide.animateTo(1f, spec)
        handoff.finish()
    }
    val page = Surface.page
    Box(Modifier.fillMaxSize().alpha(LaunchGlide.cover(glide.value)).background(page))
    val aimed = handoff.target
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer {
                val progress = LaunchGlide.slide(glide.value)
                if (aimed == null) {
                    alpha = 1f - progress
                    translationY = -LIFT.toPx() * progress
                } else {
                    val from = MARK_SIZE.toPx()
                    val to = aimed.width
                    val scale = (from + (to - from) * progress) / from
                    scaleX = scale
                    scaleY = scale
                    translationX = (aimed.center.x - size.width / 2f) * progress
                    translationY = (aimed.center.y - size.height / 2f) * progress
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        if (stage == VaultLoading.Stage.Mark || ready || reduced) {
            CentraidMark(size = MARK_SIZE)
        } else {
            CourtyardLoader(size = MARK_SIZE)
        }
    }
    if (stage != VaultLoading.Stage.Mark) {
        VaultLoadingWords(stage, hadVault, Modifier.alpha(1f - LaunchGlide.slide(glide.value)))
    }
}

/** The words under the mark, in the half of the screen it leaves free. */
@Composable
private fun VaultLoadingWords(stage: VaultLoading.Stage, hadVault: Boolean, modifier: Modifier) {
    BoxWithConstraints(modifier.fillMaxSize()) {
        Column(
            Modifier
                .fillMaxWidth()
                .padding(top = maxHeight / 2 + MARK_SIZE / 2 + 32.dp)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                VaultLoading.title(hadVault),
                style = kitTextStyle(KitType.Section),
                color = Surface.ink,
                textAlign = TextAlign.Center,
                modifier = Modifier.semantics {
                    heading()
                    liveRegion = LiveRegionMode.Polite
                }.testTag("vault-loading-title"),
            )
            Text(
                KitWords.VAULT_LOADING_LINE,
                style = kitTextStyle(KitType.Meta),
                color = Surface.meta,
                textAlign = TextAlign.Center,
            )
            if (stage == VaultLoading.Stage.Still) {
                Text(
                    KitWords.VAULT_STILL_WORKING,
                    style = kitTextStyle(KitType.Meta),
                    color = Surface.meta,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .padding(top = 14.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite }
                        .testTag("vault-loading-still"),
                )
            }
        }
    }
}

/** Where the launch mark waits for the first screen to report its lockup, at most. */
private const val TARGET_WAIT_MS: Long = 120

private val MARK_SIZE = 128.dp
private val LIFT = 24.dp
private val GLIDE = CubicBezierEasing(0.2f, 0f, 0f, 1f)

/** The hand-off's two parts, one after the other, from its whole [0, 1] progress. */
internal object LaunchGlide {
    private const val SLIDE = 0.65f

    fun slide(progress: Float): Float = GLIDE.transform((progress / SLIDE).coerceIn(0f, 1f))

    fun cover(progress: Float): Float = 1f - ((progress - SLIDE) / (1f - SLIDE)).coerceIn(0f, 1f)
}
