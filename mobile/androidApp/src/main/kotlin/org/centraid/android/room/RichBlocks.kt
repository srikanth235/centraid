package org.centraid.android.room

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CollectionInfo
import androidx.compose.ui.semantics.CollectionItemInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collectionInfo
import androidx.compose.ui.semantics.collectionItemInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomRichAlign
import centraid.core.v1.RoomRichCode
import centraid.core.v1.RoomRichPicture
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichSpanKind
import centraid.core.v1.RoomRichTable
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle

private val TARGET = 48.dp
private val BLOCK_SHAPE = RoundedCornerShape(12.dp)
private val CELL_INSET = 12.dp
private val CELL_RISE = 10.dp
private val CELL_MEASURE = 168.dp

/** The room at the page's trailing edge that a wide table scrolls out into. */
internal val LocalTableBleed = compositionLocalOf { 0.dp }

@Composable
internal fun cellTextStyle(heading: Boolean, align: RoomRichAlign? = null): TextStyle =
    kitTextStyle(if (heading) KitType.Action else KitType.Row).copy(
        fontSize = 15.sp,
        lineHeight = 20.sp,
        textAlign = when (align) {
            RoomRichAlign.ROOM_RICH_ALIGN_CENTER -> TextAlign.Center
            RoomRichAlign.ROOM_RICH_ALIGN_END -> TextAlign.End
            else -> TextAlign.Start
        },
    )

/** A cell's padding, tall enough for a finger when its words take one line. */
@Composable
internal fun cellPadding(): PaddingValues {
    val line = with(LocalDensity.current) { 20.sp.toDp() }
    return PaddingValues(horizontal = CELL_INSET, vertical = maxOf(CELL_RISE, (TARGET - line) / 2))
}

internal object NoteTableWidths {
    /** Each column as wide as its words want when they all fit, else shared, never under the column's longest word. */
    fun fit(ideal: List<Int>, least: List<Int>, room: Int): List<Int> {
        if (ideal.isEmpty()) return ideal
        val wanted = ideal.sum()
        if (wanted <= room) {
            val spare = room - wanted
            return ideal.mapIndexed { column, width -> width + spare / ideal.size + if (column < spare % ideal.size) 1 else 0 }
        }
        if (least.sum() > room) return ideal
        fun capped(cap: Int) = ideal.zip(least) { most, word -> minOf(most, maxOf(word, cap)) }
        var low = 0
        var high = ideal.max()
        while (low < high) {
            val middle = (low + high + 1) / 2
            if (capped(middle).sum() > room) high = middle - 1 else low = middle
        }
        return capped(low)
    }
}

/** The widths of a cell's words. Typing in one cell measures that cell alone. */
internal class CellMeasure(private val measurer: TextMeasurer, private val plain: TextStyle, private val strong: TextStyle) {
    private val sizes = HashMap<Pair<String, Boolean>, Pair<Int, Int>>()
    var measured = 0
        private set

    fun of(words: String, bold: Boolean): Pair<Int, Int> = sizes.getOrPut(words to bold) {
        measured++
        fun width(text: String) = measurer.measure(text, if (bold) strong else plain, softWrap = false, maxLines = 1).size.width
        width(words) to (words.split(' ').filter { it.isNotEmpty() }.maxOfOrNull(::width) ?: 0)
    }
}

private data class TableLines(val widths: List<Int> = emptyList(), val heights: List<Int> = emptyList()) {
    fun cell(row: Int, column: Int): Rect {
        val left = widths.take(column).sum().toFloat()
        val top = heights.take(row).sum().toFloat()
        return Rect(left, top, left + (widths.getOrNull(column) ?: 0), top + (heights.getOrNull(row) ?: 0))
    }

    fun at(point: Offset): Pair<Int, Int> {
        fun index(sizes: List<Int>, at: Float): Int {
            var end = 0
            return sizes.indexOfFirst { size ->
                end += size
                at < end
            }.let { if (it < 0) sizes.lastIndex else it }
        }
        return index(heights, point.y) to index(widths, point.x)
    }
}

/**
 * A table, read or written in. While it is written in, one [editor] stands over the cell with the caret and
 * moves with it, so the keyboard stays up and the other cells are not drawn again.
 */
@Composable
internal fun RichTable(
    table: RoomRichTable,
    onTap: (String) -> Unit,
    line: Int = 0,
    places: ProsePlaces? = null,
    writing: NoteSpot? = null,
    written: String = "",
    /** A tap in a cell, with how many of its drawn characters stand before it: none known when a screen reader asks. */
    onCell: ((row: Int, column: Int, within: Int?) -> Unit)? = null,
    editor: @Composable (Modifier) -> Unit = {},
) {
    val columns = table.aligns.size
    if (columns == 0 || table.rows.isEmpty()) return
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val plain = cellTextStyle(heading = false)
    val strong = cellTextStyle(heading = true)
    val measure = remember(density, plain, strong) { CellMeasure(measurer, plain, strong) }
    val natural = remember(table, writing, written, measure) { naturalWidths(table, writing, written, measure, density) }
    val bleed = LocalTableBleed.current
    val layouts = remember { HashMap<Pair<Int, Int>, TextLayoutResult>() }
    var lines by remember { mutableStateOf(TableLines()) }
    val padding = cellPadding()
    val accent = appAccent().fill
    val card = Surface.card
    val border = Surface.border
    val hairline = Surface.line

    fun within(point: Offset): Triple<Int, Int, Int> {
        val (row, column) = lines.at(point)
        val inset = with(density) { Offset(CELL_INSET.toPx(), padding.calculateTopPadding().toPx()) }
        val before = layouts[row to column]?.let { it.wordsBefore(it.getOffsetForPosition(point - lines.cell(row, column).topLeft - inset)) }
        return Triple(row, column, before ?: 0)
    }

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val room = constraints.maxWidth
        val widths = remember(natural, room) { NoteTableWidths.fit(natural.first, natural.second, room) }
        val wide = widths.sum() > room
        val out = if (wide) bleed else 0.dp
        val tapped by rememberUpdatedState(onCell)
        Box(
            Modifier
                .layout { measurable, given ->
                    val placed = measurable.measure(given.copy(minWidth = 0, maxWidth = given.maxWidth + out.roundToPx()))
                    layout(minOf(placed.width, given.maxWidth), placed.height) { placed.place(0, 0) }
                }
                .horizontalScroll(rememberScrollState(), enabled = wide)
                .padding(end = out),
        ) {
            Layout(
                content = {
                    table.rows.forEachIndexed { row, held ->
                        repeat(columns) { column ->
                            val covered = writing?.row == row && writing.column == column
                            RichCell(
                                spans = if (covered) emptyList() else held.cells.getOrNull(column)?.spans.orEmpty(),
                                heading = if (row > 0) table.rows[0].cells.getOrNull(column)?.spans.orEmpty().joinToString("") { it.text } else "",
                                row = row,
                                column = column,
                                align = table.aligns[column],
                                covered = covered,
                                onTap = onTap,
                                onCell = onCell,
                                onLayout = { layouts[row to column] = it },
                            )
                        }
                    }
                    if (writing != null) editor(Modifier.padding(padding))
                },
                modifier = Modifier
                    .clip(BLOCK_SHAPE)
                    .background(card)
                    .drawBehind {
                        var y = 0f
                        lines.heights.dropLast(1).forEachIndexed { row, height ->
                            y += height
                            drawRect(if (row == 0) border else hairline, Offset(0f, y - 1.dp.toPx()), Size(size.width, 1.dp.toPx()))
                        }
                        var x = 0f
                        lines.widths.dropLast(1).forEach { width ->
                            x += width
                            drawRect(hairline, Offset(x, 0f), Size(1.dp.toPx(), size.height))
                        }
                    }
                    .border(KitGeometry.HAIRLINE, border, BLOCK_SHAPE)
                    .drawWithContent {
                        drawContent()
                        if (writing != null) drawPath(ring(lines, writing, 1.dp.toPx(), 11.dp.toPx()), accent, style = Stroke(2.dp.toPx()))
                    }
                    .then(
                        if (onCell == null) Modifier else Modifier.pointerInput(Unit) {
                            detectTapGestures { point -> within(point).let { (row, column, before) -> tapped?.invoke(row, column, before) } }
                        },
                    )
                    .then(
                        if (places == null) Modifier else Modifier.onGloballyPositioned { at ->
                            places.placed(line, at) { point ->
                                val (row, column, before) = within(point)
                                ProsePlace(line, before, lines.cell(row, column).top + with(density) { padding.calculateTopPadding().toPx() }, row, column)
                            }
                        },
                    )
                    .semantics { collectionInfo = CollectionInfo(table.rows.size, columns) },
            ) { measurables, _ ->
                val cells = table.rows.size * columns
                val drawn = measurables.take(cells).mapIndexed { index, cell -> cell.measure(Constraints.fixedWidth(widths[index % columns])) }
                val live = measurables.getOrNull(cells)?.measure(Constraints.fixedWidth(widths[writing!!.column.coerceAtMost(columns - 1)]))
                val heights = List(table.rows.size) { row ->
                    maxOf(
                        (0 until columns).maxOf { drawn[row * columns + it].height },
                        if (row == writing?.row) live?.height ?: 0 else 0,
                    )
                }
                val now = TableLines(widths, heights)
                lines = now
                layout(widths.sum(), heights.sum()) {
                    drawn.forEachIndexed { index, cell -> now.cell(index / columns, index % columns).let { cell.place(it.left.toInt(), it.top.toInt()) } }
                    if (writing != null) now.cell(writing.row, writing.column).let { live?.place(it.left.toInt(), it.top.toInt()) }
                }
            }
        }
    }
}

private fun naturalWidths(
    table: RoomRichTable,
    writing: NoteSpot?,
    written: String,
    measure: CellMeasure,
    density: androidx.compose.ui.unit.Density,
): Pair<List<Int>, List<Int>> = with(density) {
    val columns = table.aligns.size
    val inset = 2 * CELL_INSET.roundToPx() + 1.dp.roundToPx()
    val floor = (TARGET - CELL_INSET * 2).roundToPx()
    val most = (CELL_MEASURE * fontScale).roundToPx()
    val ideal = IntArray(columns) { floor }
    val least = IntArray(columns) { floor }
    table.rows.forEachIndexed { row, held ->
        held.cells.take(columns).forEachIndexed { column, cell ->
            val live = writing?.row == row && writing.column == column
            val spans = if (live) emptyList() else cell.spans
            val words = if (live) written else spans.joinToString("") { it.text }
            val (whole, longest) = measure.of(words, row == 0 || spans.any { it.bold || it.kind.isStrong() })
            val extra = spans.sumOf { if (it.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_WEB) 18.dp.roundToPx() else if (it.kind.isStrong()) 28.dp.roundToPx() else 0 }
            val word = minOf(longest + extra, most)
            ideal[column] = maxOf(ideal[column], minOf(whole + extra, maxOf(most, word)))
            least[column] = maxOf(least[column], word)
        }
    }
    ideal.map { it + inset } to least.map { it + inset }
}

private fun RoomRichSpanKind.isStrong() = this == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_WEB || this in CHIP_KINDS

private fun ring(lines: TableLines, at: NoteSpot, inset: Float, radius: Float): Path {
    val top = at.row == 0
    val bottom = at.row == lines.heights.lastIndex
    val left = at.column == 0
    val right = at.column == lines.widths.lastIndex
    fun corner(outer: Boolean) = if (outer) CornerRadius(radius) else CornerRadius.Zero
    return Path().apply {
        addRoundRect(
            RoundRect(
                lines.cell(at.row, at.column).deflate(inset),
                topLeft = corner(top && left), topRight = corner(top && right),
                bottomRight = corner(bottom && right), bottomLeft = corner(bottom && left),
            ),
        )
    }
}

@Composable
private fun RichCell(
    spans: List<RoomRichSpan>,
    heading: String,
    row: Int,
    column: Int,
    align: RoomRichAlign,
    covered: Boolean,
    onTap: (String) -> Unit,
    onCell: ((Int, Int, Int?) -> Unit)?,
    onLayout: (TextLayoutResult) -> Unit,
) {
    val words = spans.joinToString("") { it.text }
    val spoken = listOf(heading, words).filter { it.isNotEmpty() }.joinToString(", ")
    Box(
        Modifier
            .then(
                when {
                    covered -> Modifier.clearAndSetSemantics { }
                    onCell != null -> Modifier.clearAndSetSemantics {
                        contentDescription = spoken
                        collectionItemInfo = CollectionItemInfo(row, 1, column, 1)
                        onClick {
                            onCell(row, column, null)
                            true
                        }
                    }
                    else -> Modifier.semantics { collectionItemInfo = CollectionItemInfo(row, 1, column, 1) }
                },
            )
            .padding(cellPadding()),
    ) {
        RichWords(
            spans, cellTextStyle(row == 0, align), onTap,
            if (row == 0) Modifier.semantics { heading() } else Modifier,
            strong = row == 0, live = onCell == null, spoken = if (heading.isEmpty()) "" else spoken, onLayout = onLayout,
        )
    }
}

private val CODE_PADDING = PaddingValues(horizontal = 14.dp, vertical = 12.dp)

@Composable
internal fun codeTextStyle(): TextStyle =
    kitTextStyle(KitType.Row).copy(fontFamily = FontFamily.Monospace, fontSize = 14.sp, lineHeight = 21.sp)

/** A code block: its language and Copy over the code, whose long lines scroll sideways. [words] draws or edits the code. */
@Composable
internal fun RichCode(code: RoomRichCode, onTap: (String) -> Unit, words: @Composable (Modifier) -> Unit) {
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Column(
            Modifier.fillMaxWidth().clip(BLOCK_SHAPE).background(Surface.card).border(KitGeometry.HAIRLINE, Surface.border, BLOCK_SHAPE),
        ) {
            Row(Modifier.fillMaxWidth().heightIn(min = TARGET).padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                KitText(code.label, KitType.Meta, Surface.meta, Modifier.weight(1f))
                code.copy?.takeIf { it.selector_id.isNotEmpty() }?.let { copy ->
                    Row(
                        Modifier
                            .heightIn(min = TARGET)
                            .clickable(role = Role.Button) { onTap(copy.selector_id) }
                            .testTag(copy.selector_id)
                            .padding(horizontal = 14.dp),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CentraidIcon(copy.icon.ifEmpty { "Copy" }, tint = Surface.ink, size = 15.dp)
                        KitText(copy.label, KitType.Group, Surface.ink)
                    }
                }
            }
            RoomHairline()
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val room: Dp = maxWidth - CODE_PADDING.calculateStartPadding(LayoutDirection.Ltr) - CODE_PADDING.calculateEndPadding(LayoutDirection.Ltr)
                Box(Modifier.horizontalScroll(rememberScrollState()).padding(CODE_PADDING)) {
                    words(Modifier.widthIn(min = room))
                }
            }
        }
    }
}

@Composable
internal fun CodeWords(text: String, modifier: Modifier = Modifier, onLayout: (TextLayoutResult) -> Unit = {}) {
    Text(text, modifier, style = codeTextStyle(), color = Surface.ink, softWrap = false, onTextLayout = onLayout)
}

/** A picture in the words: a tap opens it and a hold opens its menu. With no file it keeps its place. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun RichPicture(picture: RoomRichPicture, onTap: (String) -> Unit) {
    val media = picture.media
    val opens = media?.selector_id.orEmpty()
    val spoken = picture.caption.ifEmpty { media?.thumb?.alt.orEmpty() }
    var held by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Box(
            Modifier
                .fillMaxWidth()
                .clip(BLOCK_SHAPE)
                .combinedClickable(
                    role = Role.Image,
                    onLongClick = { held = true },
                    onClick = { if (opens.isEmpty()) held = true else onTap(opens) },
                )
                .testTag(opens.ifEmpty { "rich-picture-gone" })
                .semantics { contentDescription = spoken },
        ) {
            val path = (rememberDocPreview(media?.thumb) as? DocPreview.Picture)?.path ?: rememberResolvedPath(media?.thumb?.ref)
            val gap: @Composable () -> Unit = {
                Box(Modifier.fillMaxWidth().aspectRatio(16f / 9f).background(Surface.fill), contentAlignment = Alignment.Center) {
                    CentraidIcon("Image", tint = Surface.meta, size = 32.dp)
                }
            }
            if (path == null) gap() else ContentImage(path, whole = true, waiting = gap)
            HeldMenu(picture.menu, expanded = held, onDismiss = { held = false }, onTap = onTap)
        }
        if (picture.caption.isNotEmpty()) KitText(picture.caption, KitType.Meta, Surface.meta, Modifier.clearAndSetSemantics { })
    }
}
