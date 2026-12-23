package dev.centraid.android.room

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue

/** A run of the source drawn as something else: `[from, until)` shows as [shown]. */
private class Swap(val from: Int, val until: Int, val shown: String)

/** A checklist line whose `- [ ] ` is drawn as a round box: where it starts in the source, and whether it is done. */
internal class NoteCheck(val from: Int, val checked: Boolean)

/** The width the box takes in front of the line's words. */
internal const val NOTE_CHECK_SLOT = "\u2003\u2003"

internal val NOTE_CHECKLIST_MARK = Regex("(?m)^- \\[([ xX])] ")
internal val NOTE_LIST_MARK = Regex("(?m)^( *)([-*]|\\d+\\.) (?!\\[[ xX]] )")
internal val NOTE_HEADING = Regex("(?m)^(#{1,3} )[^\n]*")
internal val NOTE_WIKI = Regex("\\[\\[[^\\]\n]+]]")
internal val NOTE_BOLD = Regex("\\*\\*[^*\n]+\\*\\*")
internal val NOTE_ITALIC = Regex("""(?<![*\w])\*[^*\n]+\*(?![*\w])""")
internal val NOTE_CODE = Regex("`[^`\n]+`")

/**
 * A note's markup as the editor shows it: a checklist mark is a round box, and every other mark
 * (a link's brackets, a heading's `#`, bold's stars, code's ticks) is gone, until the caret is inside
 * that token and its source shows to be edited. The source is untouched; the mapping keeps the caret
 * on the character it stands on.
 */
internal class NoteMarkup(val raw: String, private val caret: IntRange = -1..-1) : OffsetMapping {
    private fun reaches(from: Int, until: Int) = caret.first <= until && caret.last >= from

    private fun marks(token: Regex, width: Int) = token.findAll(raw).filter { !reaches(it.range.first, it.range.last + 1) }.flatMap {
        sequenceOf(Swap(it.range.first, it.range.first + width, ""), Swap(it.range.last + 1 - width, it.range.last + 1, ""))
    }

    private val checklist = NOTE_CHECKLIST_MARK.findAll(raw).filter { !(caret.first > it.range.first && caret.first < it.range.last + 1) }.toList()

    val checks: List<NoteCheck> = checklist.map { NoteCheck(it.range.first, it.groupValues[1] != " ") }

    private val swaps: List<Swap> = (
        checklist.map { Swap(it.range.first, it.range.last + 1, NOTE_CHECK_SLOT) } +
            NOTE_HEADING.findAll(raw).filter { !reaches(it.range.first, it.range.last + 1) }.map { Swap(it.range.first, it.range.first + it.groupValues[1].length, "") } +
            marks(NOTE_WIKI, 2) + marks(NOTE_BOLD, 2) + marks(NOTE_ITALIC, 1) + marks(NOTE_CODE, 1)
        ).sortedBy { it.from }.toList()

    val shown: String = buildString {
        var at = 0
        swaps.forEach { swap ->
            append(raw, at, swap.from).append(swap.shown)
            at = swap.until
        }
        append(raw, at, raw.length)
    }

    override fun originalToTransformed(offset: Int): Int {
        var delta = 0
        for (swap in swaps) {
            if (offset <= swap.from) break
            if (offset < swap.until) return swap.from + delta + minOf(offset - swap.from, swap.shown.length)
            delta += swap.shown.length - (swap.until - swap.from)
        }
        return offset + delta
    }

    override fun transformedToOriginal(offset: Int): Int {
        var delta = 0
        for (swap in swaps) {
            val start = swap.from + delta
            if (offset <= start) break
            if (offset < start + swap.shown.length) return swap.until
            delta += swap.shown.length - (swap.until - swap.from)
        }
        return (offset - delta).coerceIn(0, raw.length)
    }
}

/** The place in [source] of the [within]th drawn character of its [line]th line, whose first drawn words are [words]. */
internal fun noteOffsetAt(source: String, line: Int, words: String, within: Int): Int {
    var start = 0
    repeat(line) {
        val end = source.indexOf('\n', start)
        if (end < 0) return source.length
        start = end + 1
    }
    val markup = NoteMarkup(source.substring(start).substringBefore('\n'))
    val lead = markup.shown.indexOf(words).coerceAtLeast(0)
    return start + maxOf(markup.raw.indexOf(words), markup.transformedToOriginal(lead + within))
}

/** A title is one paragraph, so a pasted line break is a space. */
internal fun noteTitle(typed: TextFieldValue): TextFieldValue {
    if (typed.text.none { it == '\n' || it == '\r' }) return typed
    fun oneParagraph(text: String) = text.replace(Regex("[\r\n]+"), " ")
    return TextFieldValue(oneParagraph(typed.text), TextRange(oneParagraph(typed.text.take(typed.selection.max)).length))
}
