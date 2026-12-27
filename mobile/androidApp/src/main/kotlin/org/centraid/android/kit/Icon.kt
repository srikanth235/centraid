package org.centraid.android.kit

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import org.centraid.design.CentraidCatalog
import org.centraid.design.CentraidGeometry
import java.util.concurrent.ConcurrentHashMap

/**
 * ONE ICON SET, DRAWN FROM THE EMITTED SILHOUETTES (#1020, wave A).
 *
 * The path data is `design/icons.toml`, lowered by
 * `cargo xtask design` — the same 24x24 silhouettes the
 * web renderer draws. Material's icon set is deliberately NOT used here: a
 * second set is a second product, and the one thing Home's invariant header
 * promises is that eight unlike bodies read as one grid.
 *
 * SINGLE TONE. The hand-off's mark is one stroke in one colour — no duotone, no
 * fill behind the stroke, no badge. A path the data marks `filled` is filled
 * with that same colour instead of stroked, because a few silhouettes (Play,
 * Pause) ARE their fill.
 */
@Composable
public fun CentraidIcon(
    iconKey: String,
    tint: Color,
    modifier: Modifier = Modifier,
    size: Dp = 16.dp,
    strokeWidth: Float = CentraidGeometry.APP_MARK_STROKE.toFloat(),
    /** A toggle that is on: the outline is filled in the same ink. */
    solid: Boolean = false,
) {
    val paths = remember(iconKey) { iconPaths(iconKey) }
    val viewBox = CentraidGeometry.APP_MARK_VIEW_BOX.toFloat()
    Canvas(modifier = modifier.size(size)) {
        // The silhouettes are authored at 24; the caller draws at `size`.
        val factor = this.size.minDimension / viewBox
        scale(factor, pivot = Offset.Zero) {
            paths.forEach { (path, filled) ->
                if (filled) {
                    drawPath(path = path, color = tint, style = Fill)
                } else {
                    if (solid) drawPath(path = path, color = tint, style = Fill)
                    drawPath(
                        path = path,
                        color = tint,
                        // The stroke is specified in dp. Convert to physical
                        // pixels before undoing the path scale, so density does
                        // not make every icon a hairline.
                        // Round caps and joins are the hand-off's, not a
                        // default: a mitred corner at 1.6 on a 16pt mark reads
                        // as a spike.
                        style = Stroke(
                            width = strokeWidth.dp.toPx() / factor,
                            cap = StrokeCap.Round,
                            join = StrokeJoin.Round,
                        ),
                    )
                }
            }
        }
    }
}

internal fun LayoutDirection.navigationChevron(back: Boolean): String = when (this) {
    LayoutDirection.Ltr -> if (back) "ChevronLeft" else "ChevronRight"
    LayoutDirection.Rtl -> if (back) "ChevronRight" else "ChevronLeft"
}

private val silhouettes = ConcurrentHashMap<String, List<Pair<Path, Boolean>>>()

internal fun iconPaths(iconKey: String): List<Pair<Path, Boolean>> {
    val entries = CentraidCatalog.icons[iconKey] ?: return emptyList()
    return silhouettes.computeIfAbsent(iconKey) {
        entries.map { entry ->
            val parsed = PathParser().parsePathString(spaceArcFlags(entry.d)).toPath()
            if (entry.evenOdd) parsed.fillType = PathFillType.EvenOdd
            parsed to entry.filled
        }
    }
}

private val pathNumber = Regex("[-+]?(\\d*\\.\\d+|\\d+\\.?)([eE][-+]?\\d+)?")

// SVG lets an arc's two flags run into the next number ("0 01-5 5"); Compose's parser reads "01"
// as one number and draws a different shape.
internal fun spaceArcFlags(d: String): String {
    val out = StringBuilder()
    var at = 0
    var arc = false
    var param = 0
    while (at < d.length) {
        val c = d[at]
        if (c.isLetter()) {
            arc = c == 'a' || c == 'A'
            param = 0
            out.append(c)
            at += 1
        } else if (c == ' ' || c == ',') {
            at += 1
        } else {
            val token = if (arc && (param % 7 == 3 || param % 7 == 4)) c.toString() else pathNumber.matchAt(d, at)?.value ?: c.toString()
            out.append(' ').append(token)
            at += token.length
            param += 1
        }
    }
    return out.toString()
}
