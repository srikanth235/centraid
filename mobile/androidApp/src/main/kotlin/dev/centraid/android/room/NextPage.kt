package dev.centraid.android.room

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.testTag
import dev.centraid.android.kit.KitLink

/** Asks for one page, once: Rust gives every page its own selector and says when one could not be read. */
internal class NextPageAsk(private val selectorId: String, private val failed: String, private val ask: (String) -> Unit) {
    private var asked = false

    fun nearEnd() {
        if (asked || selectorId.isEmpty() || failed.isNotEmpty()) return
        asked = true
        ask(selectorId)
    }
}

@Composable
internal fun rememberNextPageAsk(selectorId: String, failed: String, onTap: (String) -> Unit): NextPageAsk {
    val tap by rememberUpdatedState(onTap)
    return remember(selectorId, failed) { NextPageAsk(selectorId, failed) { tap(it) } }
}

/** Whether a list's end at [endY] is on a screen [height] tall, or within half of one from it. */
internal fun nearsScreen(endY: Float, height: Int): Boolean = height > 0 && endY in -height / 2f..height * 1.5f

private fun LayoutCoordinates.nearsScreen(): Boolean =
    nearsScreen(positionInRoot().y, findRootCoordinates().size.height)

/** The end of a list whose rows are laid out together: it asks by where it is, since composed is not seen. */
@Composable
internal fun NextPageFoot(selectorId: String, failed: String, onTap: (String) -> Unit) {
    if (selectorId.isEmpty()) return
    if (failed.isNotEmpty()) {
        NextPageFailed(selectorId, failed, onTap)
        return
    }
    val ask = rememberNextPageAsk(selectorId, failed, onTap)
    key(selectorId) {
        Spacer(Modifier.fillMaxWidth().onGloballyPositioned { if (it.nearsScreen()) ask.nearEnd() })
    }
}

@Composable
internal fun NextPageFailed(selectorId: String, failed: String, onTap: (String) -> Unit) {
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        KitLink(label = failed, onClick = { onTap(selectorId) }, modifier = Modifier.testTag(selectorId))
    }
}
