package org.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomPdfDrawn
import centraid.core.v1.RoomPdfPoint
import centraid.core.v1.RoomPdfStroke
import centraid.core.v1.RoomSignature
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface

private val PAPER_LINE = Color(0xFFD7D3CC)
private val PAPER_HINT = Color(0xFF6F6B64)

/** A signature on paper: the pad it is drawn on, or the kept one, which a tap uses. */
@Composable
internal fun RoomSignatureBlock(signature: RoomSignature, onTap: (String) -> Unit, onCanvas: (RoomCanvasEvent) -> Unit, modifier: Modifier = Modifier) {
    if (signature.pad) Pad(signature, onTap, onCanvas, modifier) else Kept(signature, onTap, modifier)
}

@Composable
private fun Drawing(signature: RoomSignature, live: List<Offset>, modifier: Modifier) {
    val ink = paperColor(signature.rgb)
    Canvas(modifier) {
        val style = pen(if (signature.pad) 4.dp.toPx() else maxOf(size.height / 28f, 1.5.dp.toPx()))
        signature.strokes.forEach { stroke ->
            drawPath(line(stroke.points.map { Offset(it.x.toFloat() * size.width, it.y.toFloat() * size.height) }), ink, style = style)
        }
        drawPath(line(live), ink, style = style)
    }
}

@Composable
private fun Pad(signature: RoomSignature, onTap: (String) -> Unit, onCanvas: (RoomCanvasEvent) -> Unit, modifier: Modifier) {
    var stroke by remember { mutableStateOf(emptyList<Offset>()) }
    var size by remember { mutableStateOf(Size.Zero) }
    val send by rememberUpdatedState(onCanvas)
    LaunchedEffect(signature.strokes) { stroke = emptyList() }
    val touches = remember(signature.selector_id) {
        object : PdfTouches {
            override fun down(at: Offset) {
                stroke = listOf(at)
            }

            override fun drag(points: List<Offset>) {
                stroke = stroke + points
            }

            override fun up(at: Offset) {
                if (stroke.size < 2 || size.minDimension <= 0f) {
                    stroke = emptyList()
                    return
                }
                val points = stroke.map { RoomPdfPoint(x = (it.x / size.width).toDouble(), y = (it.y / size.height).toDouble()) }
                send(RoomCanvasEvent(selector_id = signature.selector_id, pdf_drawn = RoomPdfDrawn(stroke = RoomPdfStroke(points = points))))
            }

            override fun lost() {
                stroke = emptyList()
            }
        }
    }
    val shape = RoundedCornerShape(16.dp)
    Box(
        modifier
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .fillMaxWidth()
            .background(Color.White, shape)
            .border(1.dp, Surface.border, shape),
        contentAlignment = Alignment.BottomCenter,
    ) {
        Drawing(
            signature,
            stroke,
            Modifier
                .fillMaxWidth()
                .aspectRatio(signature.aspect_milli.coerceAtLeast(100) / 1000f)
                .onSizeChanged { size = Size(it.width.toFloat(), it.height.toFloat()) }
                .pointerInput(touches) { readTouches { touches } }
                .semantics { contentDescription = signature.a11y_label }
                .testTag(signature.selector_id),
        )
        androidx.compose.foundation.layout.Column(Modifier.padding(start = 24.dp, end = 12.dp, bottom = 4.dp)) {
            Spacer(Modifier.fillMaxWidth().padding(end = 12.dp).height(1.dp).background(PAPER_LINE))
            Row(verticalAlignment = Alignment.CenterVertically) {
                KitText(signature.hint, KitType.Meta, PAPER_HINT, Modifier.weight(1f))
                signature.remove?.let { clear ->
                    Box(
                        Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .alpha(if (clear.enabled) 1f else 0.4f)
                            .clip(CircleShape)
                            .clickable(enabled = clear.enabled, role = Role.Button) { onTap(clear.selector_id) }
                            .padding(horizontal = 12.dp)
                            .testTag(clear.selector_id),
                        contentAlignment = Alignment.Center,
                    ) { KitText(clear.label, KitType.Key, Color.Black) }
                }
            }
        }
    }
}

@Composable
private fun Kept(signature: RoomSignature, onTap: (String) -> Unit, modifier: Modifier) {
    Row(modifier.fillMaxWidth().padding(start = 14.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(
            Modifier
                .weight(1f)
                .heightIn(min = 62.dp)
                .clickable(role = Role.Button) { onTap(signature.selector_id) }
                .semantics { contentDescription = signature.a11y_label }
                .testTag(signature.selector_id),
            contentAlignment = Alignment.CenterStart,
        ) {
            Drawing(
                signature,
                emptyList(),
                Modifier
                    .background(Color.White, RoundedCornerShape(8.dp))
                    .padding(8.dp)
                    .height(34.dp)
                    .aspectRatio(signature.aspect_milli.coerceAtLeast(100) / 1000f, matchHeightConstraintsFirst = true),
            )
        }
        signature.remove?.let { remove ->
            Box(
                Modifier
                    .size(48.dp)
                    .clip(CircleShape)
                    .clickable(role = Role.Button) { onTap(remove.selector_id) }
                    .semantics { contentDescription = remove.label }
                    .testTag(remove.selector_id),
                contentAlignment = Alignment.Center,
            ) { CentraidIcon(remove.icon, tint = Surface.ink, size = 18.dp) }
        }
    }
}
