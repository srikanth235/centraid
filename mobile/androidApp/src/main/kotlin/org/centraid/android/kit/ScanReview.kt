package org.centraid.android.kit

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal class ScanReview(val source: Bitmap, initial: ScanFrame) {
    var frame by mutableStateOf(initial)
    var clean by mutableStateOf(true)
    private var draft by mutableStateOf<ScanFrame?>(null)
    val adjusting get() = draft != null
    val corners get() = (draft ?: frame).corners

    fun adjust() { draft = frame }

    fun move(index: Int, offset: Offset) {
        val current = draft ?: return
        draft = current.moving(index, current.corners[index] + offset)
    }

    fun finishAdjusting(apply: Boolean) {
        val next = draft ?: return
        if (apply) {
            frame = next
            clean = true
        }
        draft = null
    }
}

internal class ScanNextPageDoor {
    private class Asking(val pageCount: Int, val review: ScanReview) {
        val choice = CompletableDeferred<ScanNextAction>()
    }

    private var current by mutableStateOf<Asking?>(null)

    suspend fun ask(pageCount: Int, review: ScanReview): ScanNextAction {
        val next = Asking(pageCount, review)
        current?.choice?.complete(ScanNextAction.CANCEL)
        current = next
        return try {
            next.choice.await()
        } finally {
            if (current === next) current = null
        }
    }

    @Composable
    fun Host() {
        val asking = current ?: return
        val review = asking.review
        val answer = { action: ScanNextAction -> asking.choice.complete(action); Unit }
        Dialog(
            onDismissRequest = {
                if (review.adjusting) review.finishAdjusting(apply = false) else answer(ScanNextAction.CANCEL)
            },
            properties = DialogProperties(usePlatformDefaultWidth = false),
        ) {
            Column(
                Modifier.fillMaxSize().background(Surface.page)
                    .padding(horizontal = KitGeometry.GUTTER, vertical = 12.dp)
                    .semantics { testTagsAsResourceId = true }
                    .testTag("scan-next-page-dialog"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                    KitLink(KitWords.CANCEL, { answer(ScanNextAction.CANCEL) }, Modifier.testTag("scan-cancel"))
                    KitText("${KitWords.PHOTO_KIND_SCAN} (${asking.pageCount})", KitType.Key, Surface.ink)
                    KitLink(KitWords.SCAN_RETAKE, {
                        review.finishAdjusting(apply = false)
                        answer(ScanNextAction.RETAKE)
                    }, Modifier.testTag("scan-retake"))
                }
                key(asking) { ScanImage(review, Modifier.weight(1f).fillMaxWidth()) }
                if (review.adjusting) {
                    KitText(KitWords.SCAN_DRAG, KitType.Meta, Surface.meta)
                    InkButton(KitWords.DONE, testTag = "scan-apply-edges") {
                        review.finishAdjusting(apply = true)
                    }
                } else {
                    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                        KitSegmented(
                            listOf(
                                KitSegment("clean", KitWords.SCAN_CLEAN, review.clean),
                                KitSegment("original", KitWords.SCAN_ORIGINAL, !review.clean),
                            ),
                            Modifier.weight(1f), "scan-mode",
                        ) { review.clean = it == "clean" }
                        KitLink(KitWords.SCAN_EDGES, review::adjust, Modifier.testTag("scan-edges"))
                    }
                    ChoiceRow {
                        if (asking.pageCount < MAX_SCAN_PAGES) {
                            OutlineButton(KitWords.SCAN_ADD, Modifier.weight(1f), testTag = "scan-add-page") {
                                answer(ScanNextAction.ADD_PAGE)
                            }
                        }
                        InkButton(KitWords.SAVE, Modifier.weight(1f), testTag = "scan-finish-pdf") {
                            answer(ScanNextAction.FINISH)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ScanImage(review: ScanReview, modifier: Modifier) {
    val source = review.source
    Box(modifier.padding(12.dp), contentAlignment = Alignment.Center) {
        val frame = review.frame
        val shown = if (review.clean && !review.adjusting) {
            val page by produceState<Bitmap?>(null, frame) {
                value = withContext(Dispatchers.Default) { cleanScanPage(source, frame) }
            }
            page
        } else source
        if (shown != null) {
            Image(shown.asImageBitmap(), null, Modifier.fillMaxSize().testTag("scan-preview"), contentScale = ContentScale.Fit)
        }
        if (review.adjusting) ScanCorners(review)
    }
}

@Composable
private fun ScanCorners(review: ScanReview) {
    val ink = Surface.ink
    val paper = Surface.page
    val aspect = review.source.width.toFloat() / review.source.height
    fun bounds(width: Float, height: Float): Offset {
        val w = minOf(width, height * aspect)
        return Offset(w, w / aspect)
    }
    Canvas(
        Modifier.fillMaxSize().testTag("scan-corners").pointerInput(review) {
            val box = bounds(size.width.toFloat(), size.height.toFloat())
            val origin = (Offset(size.width.toFloat(), size.height.toFloat()) - box) / 2f
            var corner: Int? = null
            detectDragGestures(
                onDragStart = { start ->
                    val distances = review.corners.map {
                        (origin + Offset(it.x * box.x, it.y * box.y) - start).getDistance()
                    }
                    corner = distances.indices.minByOrNull { distances[it] }?.takeIf { distances[it] <= 44.dp.toPx() }
                },
            ) { change, drag ->
                val index = corner ?: return@detectDragGestures
                change.consume()
                review.move(index, Offset(drag.x / box.x, drag.y / box.y))
            }
        },
    ) {
        val box = bounds(size.width, size.height)
        val origin = (Offset(size.width, size.height) - box) / 2f
        val points = review.corners.map { origin + Offset(it.x * box.x, it.y * box.y) }
        for ((i, point) in points.withIndex()) {
            drawLine(ink, point, points[(i + 1) % 4], 3.dp.toPx())
            drawLine(paper, point, points[(i + 1) % 4], 1.dp.toPx())
        }
        for (point in points) {
            drawCircle(ink, 10.dp.toPx(), point)
            drawCircle(paper, 7.dp.toPx(), point)
        }
    }
}
