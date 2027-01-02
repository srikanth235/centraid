package org.centraid.android.room

import androidx.compose.ui.text.TextRange
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNotePart
import centraid.core.v1.RoomNotePartKind
import centraid.core.v1.RoomRichCell
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichTable

/** One of the page's editors: a run of words, a code block, or a cell of a table. */
internal data class NoteSpot(val part: Int, val row: Int = 0, val column: Int = 0)

/** A cell's words as they are typed, and as they stand between the bars of its row. */
internal object NoteCell {
    private val breaks = Regex("[\r\n]+")

    fun written(words: String): String = words.replace(breaks, " ").replace("|", "\\|")

    fun writtenLength(words: String, upTo: Int): Int {
        val place = upTo.coerceIn(0, words.length)
        return place + words.take(place).count { it == '|' }
    }

    fun place(words: String, written: Int): Int {
        var left = written
        return words.takeWhile {
            left -= if (it == '|') 2 else 1
            left >= 0
        }.length
    }
}

private fun RoomRichTable.moved(by: Int, after: NoteSpot? = null) = copy(
    rows = rows.mapIndexed { row, held ->
        if (after != null && row < after.row) held
        else held.copy(
            cells = held.cells.mapIndexed { column, cell ->
                val here = after != null && row == after.row && column == after.column
                when {
                    here -> cell.copy(end = cell.end + by)
                    after != null && row == after.row && column < after.column -> cell
                    else -> cell.copy(start = cell.start + by, end = cell.end + by)
                }
            },
        )
    },
)

private fun RoomNotePart.moved(by: Int) = copy(
    start = start + by,
    end = end + by,
    table = table?.moved(by),
    code = code?.let { it.copy(start = it.start + by, end = it.end + by) },
)

/**
 * The body cut into its editors. A word typed in one goes back into the body at that part's place, and the
 * parts after it move along until the core has read the body again.
 */
internal class NotePage private constructor(val body: String, val parts: List<RoomNotePart>) {
    constructor(editor: RoomNoteEditor) : this(editor.body, whole(editor.parts, editor.body))

    fun read(parts: List<RoomNotePart>) = NotePage(body, whole(parts, body))

    fun kind(spot: NoteSpot): RoomNotePartKind = parts.getOrNull(spot.part)?.kind ?: RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT

    fun cell(spot: NoteSpot): RoomRichCell? =
        parts.getOrNull(spot.part)?.table?.rows?.getOrNull(spot.row)?.cells?.getOrNull(spot.column)

    fun range(spot: NoteSpot): IntRange? {
        val part = parts.getOrNull(spot.part) ?: return null
        val (start, end) = when (part.kind) {
            RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE -> cell(spot)?.let { it.start to it.end }
            RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE -> part.code?.let { it.start to it.end }
            RoomNotePartKind.ROOM_NOTE_PART_KIND_PICTURE -> null
            else -> part.start to part.end
        } ?: return null
        return if (start in 0..end && end <= body.length) start until end else null
    }

    fun words(spot: NoteSpot): String = cell(spot)?.text ?: range(spot)?.let(body::substring).orEmpty()

    fun write(words: String, spot: NoteSpot): NotePage {
        val old = range(spot) ?: return this
        val table = kind(spot) == RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE
        val bars = if (table) barsBefore(spot) else ""
        val written = bars + if (table) NoteCell.written(words) else words
        val grown = written.length - (old.last + 1 - old.first)
        return NotePage(
            body.replaceRange(old, written),
            parts.mapIndexed { index, part ->
                when {
                    index < spot.part -> part
                    index > spot.part -> if (grown == 0) part else part.moved(grown)
                    else -> part.copy(
                        end = part.end + grown,
                        table = part.table?.moved(grown, spot)?.with(spot) {
                            it.copy(
                                text = words,
                                spans = listOf(RoomRichSpan(text = NoteMarkup(words, lines = false).shown)),
                                start = old.first + bars.length,
                            )
                        },
                        code = part.code?.let { it.copy(text = words, end = it.end + grown) },
                    )
                }
            },
        )
    }

    /** A row can be written with fewer cells than are drawn: the bars it lacks up to the cell at [spot]. */
    private fun barsBefore(spot: NoteSpot): String {
        val cells = parts[spot.part].table!!.rows[spot.row].cells
        var column = spot.column
        while (column > 0 && '|' !in body.substring(cells[column - 1].end, maxOf(cells[column].start, cells[column - 1].end))) column--
        return " | ".repeat(spot.column - column)
    }

    /** A selection in the words at [spot], in the body. */
    fun place(words: TextRange, spot: NoteSpot): TextRange {
        val range = range(spot) ?: return TextRange(body.length)
        val cell = cell(spot) ?: return TextRange(range.first + words.start, range.first + words.end)
        return TextRange(
            range.first + NoteCell.writtenLength(cell.text, words.start),
            range.first + NoteCell.writtenLength(cell.text, words.end),
        )
    }

    /** A selection in the body, in the words at [spot]. */
    fun words(place: TextRange, spot: NoteSpot): TextRange {
        val range = range(spot) ?: return TextRange.Zero
        val cell = cell(spot)
        fun within(at: Int) = (at - range.first).coerceIn(0, range.last + 1 - range.first)
            .let { if (cell == null) it else NoteCell.place(cell.text, it) }
        return TextRange(within(place.start), within(place.end))
    }

    /** The editor that holds [place]. Two empty cells can share a place, so [near] stays when it still holds it. */
    fun spot(place: Int, near: NoteSpot? = null): NoteSpot {
        if (near != null && range(near)?.let { place in it.first..it.last + 1 } == true) return near
        val index = parts.indexOfLast { it.start <= place }.coerceAtLeast(0)
        var nearest = NoteSpot(index)
        parts[index].table?.rows?.forEachIndexed { row, held ->
            held.cells.forEachIndexed { column, cell ->
                if (cell.start <= place) {
                    nearest = NoteSpot(index, row, column)
                    if (place <= cell.end) return nearest
                }
            }
        }
        return nearest
    }

    /** Where the [within]th character drawn at a place on [line] stands in the body, and where that line starts. */
    fun tapped(line: RoomRichLine, at: ProsePlace): Pair<Int, Int>? = when (line.kind) {
        RoomRichLineKind.ROOM_RICH_LINE_KIND_TABLE -> line.table?.rows?.getOrNull(at.row)?.cells?.getOrNull(at.column)?.let { cell ->
            val first = cell.spans.firstOrNull()?.text.orEmpty()
            cell.start + NoteCell.writtenLength(cell.text, noteOffsetAt(cell.text, 0, first, at.within)) to cell.start
        }
        RoomRichLineKind.ROOM_RICH_LINE_KIND_CODE -> line.code?.let { it.start + at.within.coerceAtMost(it.text.length) to it.start }
        RoomRichLineKind.ROOM_RICH_LINE_KIND_PICTURE -> null
        else -> {
            val first = line.spans.firstOrNull()?.text.orEmpty()
            noteOffsetAt(body, line.source_line, first, at.within) to noteOffsetAt(body, line.source_line, first, 0)
        }
    }

    /** The heading a cell stands under, for a screen reader. */
    fun heading(spot: NoteSpot): String = if (spot.row > 0) cell(NoteSpot(spot.part, 0, spot.column))?.text.orEmpty() else ""

    /** Whether Backspace at [place] in the words at [spot] would join them to the table, code or picture above. */
    fun joinsAbove(spot: NoteSpot, place: Int): Boolean {
        if (spot.part == 0 || kind(spot) != RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT) return false
        if (place == 0) return true
        val words = words(spot)
        return place == 1 && parts[spot.part - 1].table != null && words.startsWith('\n') && words.length > 1 && words[1] != '\n'
    }

    /** Whether the Return typed before [caret] opened a code block, or was on an empty line of one, which leaves it. */
    fun opensOrLeavesCode(spot: NoteSpot, caret: Int): Boolean {
        val line = words(spot).take(caret - 1).substringAfterLast('\n').trim()
        return when (kind(spot)) {
            RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE -> line.isEmpty()
            RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT -> line.startsWith("```") || line.startsWith("~~~")
            else -> false
        }
    }

    val endsInWords: Boolean get() = parts.last().kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT

    /** Where the last words end, or the body when it holds none. */
    val end: Int get() = parts.lastOrNull { it.kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT }?.end ?: body.length

    private companion object {
        fun whole(parts: List<RoomNotePart>, body: String) =
            parts.ifEmpty { listOf(RoomNotePart(kind = RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT, end = body.length)) }

        fun RoomRichTable.with(spot: NoteSpot, change: (RoomRichCell) -> RoomRichCell) = copy(
            rows = rows.mapIndexed { row, held ->
                if (row != spot.row) held
                else held.copy(cells = held.cells.mapIndexed { column, cell -> if (column == spot.column) change(cell) else cell })
            },
        )
    }
}
