package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.round
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.toSize
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichSpanKind
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.drawIcon
import org.centraid.android.kit.iconPaths
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.theme.centraidColor
import org.centraid.design.CentraidCatalog

internal class ProseTap(val offset: Int, val lead: Int, val at: ProsePlace)

/** A place in the drawn words: the line, how far into its words, and the cell when it is in a table. */
internal class ProsePlace(val line: Int, val within: Int, val top: Float = 0f, val row: Int = 0, val column: Int = 0)

/** The drawn lines and the text the member edits are two views of the same text; this carries a place from one to the other. */
internal class ProsePlaces {
    private val layouts = HashMap<Int, TextLayoutResult>()
    private val places = HashMap<Int, Pair<LayoutCoordinates, ((Offset) -> ProsePlace)?>>()
    var page: LayoutCoordinates? = null
    var prose: LayoutCoordinates? = null
    var tap: ProseTap? = null

    fun laidOut(line: Int, layout: TextLayoutResult) { layouts[line] = layout }

    /** [find] reads a place in a line that is more than one run of words. */
    fun placed(line: Int, at: LayoutCoordinates, find: ((Offset) -> ProsePlace)? = null) { places[line] = at to find }

    fun point(part: LayoutCoordinates?, at: Offset): Offset? = part?.takeIf { it.isAttached }?.localToRoot(at)

    fun isBelow(point: Offset): Boolean = prose?.takeIf { it.isAttached }?.let { point.y > it.positionInRoot().y + it.size.height } == true

    fun drawnAt(point: Offset, lines: Int): ProsePlace? {
        val drawn = places.filter { (line, at) -> line < lines && at.first.isAttached }
            .map { (line, at) -> line to Rect(at.first.positionInRoot(), at.first.size.toSize()) }
        if (drawn.isEmpty() || point.y > drawn.maxOf { it.second.bottom }) return null
        val (line, bounds) = drawn.minBy { (_, at) -> maxOf(at.top - point.y, point.y - at.bottom, 0f) }
        val within = point - bounds.topLeft
        places.getValue(line).second?.let { find -> return find(within).let { ProsePlace(line, it.within, bounds.top + it.top, it.row, it.column) } }
        return ProsePlace(line, layouts[line]?.let { it.wordsBefore(it.getOffsetForPosition(within)) } ?: 0, bounds.top)
    }

    fun hit(point: Offset, lines: List<RoomRichLine>, page: NotePage): ProseTap? {
        val at = drawnAt(point, lines.size) ?: return null
        val (offset, lead) = page.tapped(lines[at.line], at) ?: return null
        return ProseTap(offset, lead, at)
    }
}

/** How many of the words' own characters stand before [offset]: the arrow after a web link is none of them. */
internal fun TextLayoutResult.wordsBefore(offset: Int): Int =
    offset - layoutInput.text.text.take(offset).count { it == NOTE_LINK_SLOT[0] }

/** The mark a list line starts with, by its depth: a dot, a ring, then a square. */
internal fun DrawScope.drawListMark(depth: Int, center: Offset, ink: Color) {
    val size = if (depth < 2) 6.dp.toPx() else 5.dp.toPx()
    when (depth) {
        0 -> drawCircle(ink, size / 2, center)
        1 -> 1.5.dp.toPx().let { width -> drawCircle(ink, (size - width) / 2, center, style = Stroke(width)) }
        else -> drawRect(ink, center - Offset(size / 2, size / 2), Size(size, size))
    }
}

@Composable
internal fun RoomRichText(
    lines: List<RoomRichLine>,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    places: ProsePlaces? = null,
    /** Words beside the page's own, drawn smaller and in the meta ink. */
    small: Boolean = false,
    words: TextStyle = kitTextStyle(if (small) KitType.Meta else KitType.Row),
    growing: Boolean = false,
) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(NOTE_STACK_GAP)) {
        lines.forEachIndexed { index, line ->
            val table = line.table
            val code = line.code
            val picture = line.picture
            val above = lines.getOrNull(index - 1)
            if (above != null && (line.isBlock() || above.isBlock()) && !line.isBlank() && !above.isBlank()) {
                Spacer(Modifier.height(NOTE_BLANK_SEAM))
            }
            if (line.isBlank()) {
                Spacer(Modifier.height(NOTE_BLANK_SEAM))
            } else if (table != null) {
                RichTable(table, onTap, line = index, places = places)
            } else if (code != null) {
                RichCode(code, onTap) { room ->
                    CodeWords(
                        code.text,
                        room.then(if (places != null) Modifier.onGloballyPositioned { places.placed(index, it) } else Modifier),
                    ) { places?.laidOut(index, it) }
                }
            } else if (picture != null) {
                RichPicture(picture, onTap)
            } else {
                val check = line.kind == RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK
                val firstLine = if (check) with(LocalDensity.current) { words.lineHeight.toDp() } else 0.dp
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
                        RoomRichLineKind.ROOM_RICH_LINE_KIND_BULLET -> {
                            val ink = Surface.meta
                            Text(
                                "•",
                                Modifier.align(Alignment.Top).clearAndSetSemantics { }.drawWithContent { drawListMark(line.depth, center, ink) },
                                style = words,
                            )
                        }
                        RoomRichLineKind.ROOM_RICH_LINE_KIND_NUMBERED -> Text(line.marker, Modifier.align(Alignment.Top), style = words, color = Surface.meta)
                        else -> Unit
                    }
                    val heading = line.kind == RoomRichLineKind.ROOM_RICH_LINE_KIND_HEADING
                    RichWords(
                        line.spans,
                        if (heading && line.level <= 2) kitTextStyle(KitType.Section) else words,
                        onTap,
                        Modifier.weight(1f)
                            .then(if (check) Modifier.padding(vertical = (checkHeight - firstLine) / 2) else Modifier)
                            .then(if (places != null) Modifier.onGloballyPositioned { places.placed(index, it) } else Modifier)
                            .then(if (heading) Modifier.semantics { heading() } else Modifier),
                        strong = heading,
                        ink = if (line.done || small) Surface.meta else Surface.ink,
                        done = line.done,
                        spoken = if (check) "" else line.a11y_label,
                        onLayout = { places?.laidOut(index, it) },
                        growing = growing && index == lines.lastIndex,
                    )
                }
            }
        }
    }
}

private fun RoomRichLine.isBlank() = kind == RoomRichLineKind.ROOM_RICH_LINE_KIND_BLANK

private fun RoomRichLine.isBlock() = table != null || code != null || picture != null

internal fun RoomRichLine.isWords() = !isBlank() && !isBlock()

internal val CHIP_KINDS = setOf(
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_LINK,
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MENTION,
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING,
    RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED,
)

/** With the space of its own figure, the arrow stands clear of the word before it and the one after. */
internal val NOTE_LINK_ROOM = 6.sp

/** Where a web link is drawn in the words, and the room its arrow takes. */
internal class LinkPlace(val from: Int, val until: Int, val arrow: Boolean)

internal fun TextLayoutResult.eachPiece(from: Int, until: Int, each: (line: Int, box: Rect) -> Unit) {
    if (from >= until || until > layoutInput.text.length) return
    for (line in getLineForOffset(from)..getLineForOffset(until - 1)) {
        val first = maxOf(from, getLineStart(line))
        val last = minOf(until, getLineEnd(line, visibleEnd = true))
        if (last <= first) continue
        val start = getBoundingBox(first)
        val end = getBoundingBox(last - 1)
        each(line, Rect(minOf(start.left, end.left), getLineTop(line), maxOf(start.right, end.right), getLineBottom(line)))
    }
}

/** What stands behind the words and after them: a highlight's ground, a web link's underline and its arrow. */
internal fun Modifier.richMarks(
    layout: () -> TextLayoutResult?,
    highlights: List<IntRange>,
    links: List<LinkPlace>,
): Modifier = if (highlights.isEmpty() && links.isEmpty()) this else composed {
    val ground = centraidColor("noteHighlight")
    val rule = Surface.stroke
    val ink = Surface.ink
    val arrow = remember { iconPaths("OpenExternal") }
    drawBehind {
        val drawn = layout() ?: return@drawBehind
        val radius = CornerRadius(3.dp.toPx())
        highlights.forEach { range ->
            drawn.eachPiece(range.first, range.last + 1) { _, box ->
                val pad = 2.dp.toPx()
                drawRoundRect(ground, Offset(box.left - pad, box.top), Size(box.width + 2 * pad, box.height), radius)
            }
        }
        links.forEach { link ->
            drawn.eachPiece(link.from, link.until) { line, box ->
                val y = drawn.getLineBaseline(line) + 3.dp.toPx()
                drawLine(rule, Offset(box.left, y), Offset(box.right, y), 1.dp.toPx())
            }
            if (link.arrow && link.until < drawn.layoutInput.text.length) {
                val slot = drawn.getBoundingBox(link.until)
                val side = 12.sp.toPx()
                translate(slot.center.x - side / 2, slot.center.y - side / 2) { drawIcon(arrow, ink, side) }
            }
        }
    }
}

@Composable
internal fun RichWords(
    spans: List<RoomRichSpan>,
    style: TextStyle,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    strong: Boolean = false,
    ink: Color = Surface.ink,
    done: Boolean = false,
    /** Off where a tap on the words puts the caret there. */
    live: Boolean = true,
    spoken: String = "",
    onLayout: (TextLayoutResult) -> Unit = {},
    growing: Boolean = false,
) {
    if (spans.none { it.kind in CHIP_KINDS }) return RichRun(spans, style, onTap, modifier, strong, ink, done, live, spoken, onLayout, 0.dp, growing)
    BoxWithConstraints(modifier) { RichRun(spans, style, onTap, Modifier, strong, ink, done, live, spoken, onLayout, maxWidth, growing) }
}

@Composable
private fun RichRun(
    spans: List<RoomRichSpan>,
    style: TextStyle,
    onTap: (String) -> Unit,
    modifier: Modifier,
    strong: Boolean,
    ink: Color,
    done: Boolean,
    live: Boolean,
    spoken: String,
    onLayout: (TextLayoutResult) -> Unit,
    room: Dp,
    growing: Boolean,
) {
    val density = LocalDensity.current
    val measure = rememberTextMeasurer()
    val text = AnnotatedString.Builder()
    val inline = linkedMapOf<String, InlineTextContent>()
    val highlights = mutableListOf<IntRange>()
    val links = mutableListOf<Pair<RoomRichSpan, LinkPlace>>()
    spans.forEachIndexed { index, span ->
        val from = text.length
        if (span.kind in CHIP_KINDS) {
            val accent = appAccent(span.hue_key)
            val missing = span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING
            val trashed = span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED
            val tone = when { missing -> StateColor.Red.text; trashed -> Surface.meta; else -> accent.text }
            val fill = when { missing -> StateColor.Red.tint; trashed -> Surface.fill; else -> accent.tint ?: Surface.fill }
            val glyph = if (span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MENTION) "User" else CentraidCatalog.byId[span.hue_key]?.iconKey.orEmpty()
            val glyphWidth = if (glyph.isEmpty()) 0.dp else 20.dp
            val tail = noteChipTail(spans.getOrNull(index + 1)?.text?.trimStart()?.firstOrNull())
            val measured = measure.measure(span.text, style.copy(fontWeight = FontWeight.SemiBold)).size.width + 1
            val width = with(density) { (minOf(measured + (NOTE_CHIP_PAD + tail + glyphWidth).toPx(), room.toPx()) / style.fontSize.toPx()).em }
            val key = "rich-$index"
            text.appendInlineContent(key, span.text)
            inline[key] = InlineTextContent(Placeholder(width, 1.65.em, PlaceholderVerticalAlign.Center)) {
                Row(
                    Modifier.fillMaxSize().clip(RoundedCornerShape(8.dp)).background(fill)
                        .then(if (live && span.selector_id.isNotEmpty()) Modifier.clickable(role = Role.Button) { onTap(span.selector_id) }.testTag(span.selector_id) else Modifier)
                        .padding(start = NOTE_CHIP_PAD, end = tail),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (glyph.isNotEmpty()) CentraidIcon(glyph, tint = tone, size = 16.dp)
                    Text(
                        span.text, style = style.copy(fontWeight = FontWeight.SemiBold), color = tone, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        textDecoration = if (span.strike) TextDecoration.LineThrough else null,
                    )
                }
            }
        } else {
            val web = span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_WEB
            val removed = span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_REMOVED
            val color = when {
                span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_ADDED -> StateColor.Green.text
                removed || span.strike -> Surface.meta
                else -> ink
            }
            val fill = when (span.kind) {
                RoomRichSpanKind.ROOM_RICH_SPAN_KIND_ADDED -> StateColor.Green.tint
                RoomRichSpanKind.ROOM_RICH_SPAN_KIND_CODE -> if (span.highlight) Color.Unspecified else Surface.fill
                else -> Color.Unspecified
            }
            val look = SpanStyle(
                color = color, background = fill,
                fontFamily = if (span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_CODE) FontFamily.Monospace else null,
                fontWeight = if (span.bold || strong || web) FontWeight.SemiBold else null,
                fontStyle = if (span.italic) FontStyle.Italic else null,
                textDecoration = if (removed || done || span.strike) TextDecoration.LineThrough else null,
            )
            val afterChip = index > 0 && spans[index - 1].kind in CHIP_KINDS
            val words = if (afterChip && span.text.trimStart().firstOrNull()?.let { it in ".,;:!?)" } == true) span.text.trimStart() else span.text
            val opens = web && live && span.selector_id.isNotEmpty()
            text.withStyle(look) {
                if (opens) withLink(LinkAnnotation.Clickable(span.selector_id) { onTap(span.selector_id) }) { append(words) } else append(words)
            }
            if (web) {
                // Two spans of one link carry one arrow, after the last.
                val arrow = spans.getOrNull(index + 1)?.selector_id != span.selector_id || span.selector_id.isEmpty()
                links += span to LinkPlace(from, text.length, arrow)
                if (arrow) text.withStyle(SpanStyle(letterSpacing = NOTE_LINK_ROOM)) { append(NOTE_LINK_SLOT) }
            }
        }
        if (span.highlight) highlights += from until text.length
    }
    if (growing) {
        text.appendInlineContent(GROWING, " ")
        inline[GROWING] = InlineTextContent(with(density) { Placeholder((GROWING_GAP + GROWING_DOT).toSp(), GROWING_DOT.toSp(), PlaceholderVerticalAlign.TextCenter) }) {
            GrowingDot(Modifier.padding(start = GROWING_GAP))
        }
    }
    val said = text.toAnnotatedString()
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    var held by remember { mutableStateOf<Pair<RoomRichSpan, Offset>?>(null) }
    val menus = if (live) links.filter { (span, _) -> span.menu != null } else emptyList()
    Box(modifier) {
        Text(
            said, inlineContent = inline, style = style, color = Surface.ink,
            onTextLayout = {
                layout = it
                onLayout(it)
            },
            modifier = Modifier.fillMaxWidth()
                .richMarks({ layout }, highlights, links.map { it.second })
                .then(if (menus.isEmpty()) Modifier else Modifier.linkHold(said, { layout }, menus, onTap) { span, at -> held = span to at })
                .then(if (spoken.isNotEmpty()) Modifier.semantics { contentDescription = spoken } else Modifier),
        )
        held?.let { (span, at) ->
            Box(Modifier.offset { at.round() }) {
                HeldMenu(span.menu, expanded = true, onDismiss = { held = null }, onTap = onTap)
            }
        }
    }
}

private const val GROWING = "growing"
private val GROWING_DOT = 8.dp
private val GROWING_GAP = 4.dp

@Composable
internal fun GrowingDot(modifier: Modifier = Modifier) {
    Box(modifier.size(GROWING_DOT).background(Surface.ink, CircleShape))
}

/** A hold on a web link opens its menu; a screen reader finds its choices among the words' actions. */
private fun Modifier.linkHold(
    said: AnnotatedString,
    layout: () -> TextLayoutResult?,
    menus: List<Pair<RoomRichSpan, LinkPlace>>,
    onTap: (String) -> Unit,
    onHold: (RoomRichSpan, Offset) -> Unit,
): Modifier = pointerInput(said) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        val drawn = layout() ?: return@awaitEachGesture
        val (span, place) = menus.firstOrNull { (_, place) ->
            (drawn.getLineForOffset(place.from)..drawn.getLineForOffset(place.until - 1)).any { line ->
                val first = maxOf(place.from, drawn.getLineStart(line))
                val last = minOf(place.until, drawn.getLineEnd(line))
                last > first && down.position.x in drawn.getBoundingBox(first).left..drawn.getBoundingBox(last - 1).right &&
                    down.position.y in drawn.getLineTop(line)..drawn.getLineBottom(line)
            }
        } ?: return@awaitEachGesture
        try {
            withTimeout(viewConfiguration.longPressTimeoutMillis) { waitForUpOrCancellation(PointerEventPass.Initial) }
        } catch (_: PointerEventTimeoutCancellationException) {
            onHold(span, drawn.getBoundingBox(place.from).bottomLeft)
            do {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                event.changes.forEach { it.consume() }
            } while (event.changes.any { it.pressed })
        }
    }
}.semantics {
    customActions = menus.flatMap { (span, _) ->
        span.menu?.sections.orEmpty().flatMap { it.items }.map { item ->
            CustomAccessibilityAction("${item.label}, ${span.text}") {
                onTap(item.selector_id)
                true
            }
        }
    }
}

/** The menu a hold opens, under the name of what was held. */
@Composable
internal fun HeldMenu(menu: RoomMenu?, expanded: Boolean, onDismiss: () -> Unit, onTap: (String) -> Unit) {
    if (menu == null) return
    val named = if (menu.title.isEmpty()) menu
    else menu.copy(sections = menu.sections.mapIndexed { index, section -> if (index == 0) section.copy(heading = menu.title) else section })
    RoomDropdownMenu(named, expanded, onDismiss) { id ->
        onDismiss()
        onTap(id)
    }
}
