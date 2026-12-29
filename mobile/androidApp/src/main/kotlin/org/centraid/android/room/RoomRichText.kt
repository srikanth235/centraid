package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.toSize
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpanKind
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberInsetPress
import org.centraid.design.CentraidCatalog

internal class ProseTap(val offset: Int, val lead: Int, val top: Float)

/** A place in the drawn words: the line, and how far into its words. */
internal class ProsePlace(val line: Int, val within: Int, val top: Float)

/** The drawn lines and the text the member edits are two views of the same text; this carries a place from one to the other. */
internal class ProsePlaces {
    private val layouts = HashMap<Int, TextLayoutResult>()
    private val places = HashMap<Int, LayoutCoordinates>()
    var page: LayoutCoordinates? = null
    var prose: LayoutCoordinates? = null
    var tap: ProseTap? = null

    fun laidOut(line: Int, layout: TextLayoutResult) { layouts[line] = layout }

    fun placed(line: Int, at: LayoutCoordinates) { places[line] = at }

    fun point(part: LayoutCoordinates?, at: Offset): Offset? = part?.takeIf { it.isAttached }?.localToRoot(at)

    fun isBelow(point: Offset): Boolean = prose?.takeIf { it.isAttached }?.let { point.y > it.positionInRoot().y + it.size.height } == true

    fun drawnAt(point: Offset, lines: Int): ProsePlace? {
        val drawn = (0 until lines).mapNotNull { line ->
            places[line]?.takeIf { it.isAttached }?.let { line to Rect(it.positionInRoot(), it.size.toSize()) }
        }
        if (drawn.isEmpty() || point.y > drawn.maxOf { it.second.bottom }) return null
        val (line, bounds) = drawn.minBy { (_, bounds) -> maxOf(bounds.top - point.y, point.y - bounds.bottom, 0f) }
        return ProsePlace(line, layouts[line]?.getOffsetForPosition(point - bounds.topLeft) ?: 0, bounds.top)
    }

    fun hit(point: Offset, lines: List<RoomRichLine>, source: String): ProseTap? {
        val at = drawnAt(point, lines.size) ?: return null
        val words = lines[at.line].spans.firstOrNull()?.text.orEmpty()
        return ProseTap(noteOffsetAt(source, at.line, words, at.within), noteOffsetAt(source, at.line, words, 0), at.top)
    }
}

@Composable
internal fun RoomRichText(
    lines: List<RoomRichLine>,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    places: ProsePlaces? = null,
) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(NOTE_STACK_GAP)) {
        lines.forEachIndexed { index, line ->
            if (line.kind == RoomRichLineKind.ROOM_RICH_LINE_KIND_BLANK) {
                Spacer(Modifier.height(NOTE_BLANK_SEAM))
            } else {
                val check = line.kind == RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK
                val firstLine = if (check) with(LocalDensity.current) { kitTextStyle(KitType.Row).lineHeight.toDp() } else 0.dp
                val checkHeight = maxOf(NOTE_CHECK_PITCH - NOTE_STACK_GAP, firstLine)
                Row(
                    Modifier.fillMaxWidth().padding(start = NOTE_LIST_STEP * line.depth),
                    horizontalArrangement = Arrangement.spacedBy(NOTE_LIST_GAP),
                    verticalAlignment = if (check) Alignment.Top else Alignment.CenterVertically,
                ) {
                    when (line.kind) {
                        RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK -> {
                            val accent = appAccent()
                            val press = rememberInsetPress()
                            Box(Modifier.size(NOTE_CHECK_SIZE, checkHeight), contentAlignment = Alignment.Center) { Box(
                                Modifier.requiredSize(NOTE_CHECK_PITCH)
                                    .then(press.toggle(line.done, Role.Checkbox, enabled = line.toggle_selector_id.isNotEmpty()) { onTap(line.toggle_selector_id) })
                                    .testTag(line.toggle_selector_id.ifEmpty { "rich-check-readonly" })
                                    .semantics { if (line.a11y_label.isNotEmpty()) contentDescription = line.a11y_label },
                                contentAlignment = Alignment.Center,
                            ) {
                                Box(
                                    Modifier.size(NOTE_CHECK_SIZE).then(press.face(filled = line.done))
                                        .then(if (line.done) Modifier.background(accent.fill) else Modifier.border(1.6.dp, Surface.stroke, CircleShape)),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    if (line.done) CentraidIcon("Check", tint = accent.onFill, size = 11.dp)
                                }
                            } }
                        }
                        RoomRichLineKind.ROOM_RICH_LINE_KIND_BULLET -> Text("•", Modifier.align(Alignment.Top), style = kitTextStyle(KitType.Row), color = Surface.meta)
                        RoomRichLineKind.ROOM_RICH_LINE_KIND_NUMBERED -> Text(line.marker, Modifier.align(Alignment.Top), style = kitTextStyle(KitType.Row), color = Surface.meta)
                        else -> Unit
                    }
                    RichWords(
                        line, onTap,
                        Modifier.weight(1f)
                            .then(if (check) Modifier.padding(vertical = (checkHeight - firstLine) / 2) else Modifier)
                            .then(if (places != null) Modifier.onGloballyPositioned { places.placed(index, it) } else Modifier),
                        onLayout = { places?.laidOut(index, it) },
                    )
                }
            }
        }
    }
}

private val CHIP_KINDS = setOf(
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_LINK,
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MENTION,
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING,
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED,
)

@Composable
private fun RichWords(line: RoomRichLine, onTap: (String) -> Unit, modifier: Modifier, onLayout: (TextLayoutResult) -> Unit) {
    val heading = line.kind == RoomRichLineKind.ROOM_RICH_LINE_KIND_HEADING
    val style = kitTextStyle(if (heading && line.level <= 2) KitType.Section else KitType.Row)
    val density = LocalDensity.current
    val measure = rememberTextMeasurer()
    BoxWithConstraints(modifier) {
        val text = AnnotatedString.Builder()
        val inline = linkedMapOf<String, InlineTextContent>()
        line.spans.forEachIndexed { index, span ->
            val chip = span.kind in CHIP_KINDS
            if (chip) {
                val accent = appAccent(span.hue_key)
                val missing = span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING
                val trashed = span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED
                val ink = when { missing -> StateColor.Red.text; trashed -> Surface.meta; else -> accent.text }
                val fill = when { missing -> StateColor.Red.tint; trashed -> Surface.fill; else -> accent.tint ?: Surface.fill }
                val glyph = if (span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MENTION) "User" else CentraidCatalog.byId[span.hue_key]?.iconKey.orEmpty()
                val glyphWidth = if (glyph.isEmpty()) 0.dp else 20.dp
                val tail = noteChipTail(line.spans.getOrNull(index + 1)?.text?.trimStart()?.firstOrNull())
                val measured = measure.measure(span.text, style.copy(fontWeight = FontWeight.SemiBold)).size.width + 1
                val width = with(density) { (minOf(measured + (NOTE_CHIP_PAD + tail + glyphWidth).toPx(), maxWidth.toPx()) / style.fontSize.toPx()).em }
                val key = "rich-$index"
                text.appendInlineContent(key, span.text)
                inline[key] = InlineTextContent(Placeholder(width, 1.65.em, PlaceholderVerticalAlign.Center)) {
                    Row(
                        Modifier.fillMaxSize().clip(RoundedCornerShape(8.dp)).background(fill)
                            .then(if (span.selector_id.isNotEmpty()) Modifier.clickable(role = Role.Button) { onTap(span.selector_id) }.testTag(span.selector_id) else Modifier)
                            .padding(start = NOTE_CHIP_PAD, end = tail),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (glyph.isNotEmpty()) CentraidIcon(glyph, tint = ink, size = 16.dp)
                        Text(span.text, style = style.copy(fontWeight = FontWeight.SemiBold), color = ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            } else {
                val color = when (span.kind) {
                    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_ADDED -> StateColor.Green.text
                    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_REMOVED -> Surface.meta
                    else -> if (line.done) Surface.meta else Surface.ink
                }
                val fill = when (span.kind) {
                    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_ADDED -> StateColor.Green.tint
                    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_CODE -> Surface.fill
                    else -> Color.Unspecified
                }
                text.withStyle(SpanStyle(
                    color = color, background = fill,
                    fontFamily = if (span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_CODE) FontFamily.Monospace else null,
                    fontWeight = if (span.bold || heading) FontWeight.SemiBold else null,
                    fontStyle = if (span.italic) FontStyle.Italic else null,
                    textDecoration = if (span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_REMOVED || line.done) TextDecoration.LineThrough else null,
                )) {
                    val afterChip = index > 0 && line.spans[index - 1].kind in CHIP_KINDS
                    append(if (afterChip && span.text.trimStart().firstOrNull()?.let { it in ".,;:!?)" } == true) span.text.trimStart() else span.text)
                }
            }
        }
        Text(text.toAnnotatedString(), inlineContent = inline, style = style, color = Surface.ink, onTextLayout = onLayout, modifier = Modifier.fillMaxWidth()
            .then(if (heading) Modifier.semantics { heading() } else Modifier)
            .then(if (line.kind != RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK && line.a11y_label.isNotEmpty()) Modifier.semantics { contentDescription = line.a11y_label } else Modifier))
    }
}
