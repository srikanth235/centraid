package org.centraid.android.room

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue

/** A run of the source drawn as something else: `[from, until)` shows as [shown]. */
private class Swap(val from: Int, val until: Int, val shown: String)

/** A checklist line whose `- [ ] ` is drawn as a round box: where its mark starts in the source, its indent, and whether it is done. */
internal class NoteCheck(val from: Int, val checked: Boolean, val indent: Int = 0) {
    val depth: Int get() = indent / 2
}

/** A list line: its indent, and where its `- ` or `1. ` stands. */
internal class NoteItem(val from: Int, val indent: Int, val mark: String) {
    val drawn: Boolean get() = !mark[0].isDigit()
    val depth: Int get() = indent / 2
}

/** The width the box takes in front of the line's words. */
internal const val NOTE_CHECK_SLOT = "\u2003"

/** The room the arrow takes after a web link. */
internal const val NOTE_LINK_SLOT = "\u2007"

private val NOTE_CHECKLIST_MARK = Regex("(?m)^( *)[-*+] \\[([ xX])](?: |$)")
private val NOTE_LIST_MARK = Regex("(?m)^( *)([-*+]|\\d{1,9}\\.) (?!\\[[ xX]](?: |$))")
internal val NOTE_HEADING = Regex("(?m)^(#{1,3} )[^\n]*")
private val NOTE_AT = Regex("(?<=^|\\s)@[\\p{L}\\p{N}_.-]+")

internal enum class NoteMark { BOLD, ITALIC, STRIKE, HIGHLIGHT, CODE, WIKI, LINK, ADDRESS }

/** A run of words between its marks: the first [open] characters of `[from, until)` and the last [close] are the marks. */
internal class NoteToken(val mark: NoteMark, val from: Int, val until: Int, val open: Int, val close: Int) {
    fun reaches(first: Int, last: Int) = first <= until && last >= from
    fun holds(first: Int, last: Int) = from <= first && last <= until
}

/** The marks inside each line, read by the rules of `crates/vault/src/rich_text.rs`, so the words look the same while they are written. */
internal class NoteInlineReader private constructor(private val text: String) {
    private val tokens = mutableListOf<NoteToken>()

    /** Where the line's last `](` stands: a `[` after it opens no link. */
    private var lastLink = -1

    private fun read(from: Int, to: Int, inside: Set<NoteMark>) {
        var at = from
        while (at < to) at = token(at, from, to, inside) ?: (at + 1)
    }

    private fun token(at: Int, from: Int, to: Int, inside: Set<NoteMark>): Int? {
        val mark = text[at]
        val double = at + 1 < to && text[at + 1] == mark
        return when (mark) {
            '[' -> wiki(at, to) ?: link(at, to)
            '`' -> code(at, to)
            '*' -> marked(at, from, to, if (double) 2 else 1, if (double) NoteMark.BOLD else NoteMark.ITALIC, inside)
            '~', '=' ->
                if (!double || text.getOrNull(at + 2)?.takeIf { at + 2 < to } == mark) null
                else marked(at, from, to, 2, if (mark == '~') NoteMark.STRIKE else NoteMark.HIGHLIGHT, inside)
            'h', 'H', 'w', 'W' -> address(at, from, to)
            else -> null
        }
    }

    private fun wiki(at: Int, to: Int): Int? {
        if (!text.startsWith("[[", at)) return null
        val close = text.indexOf("]]", at + 2).takeIf { it >= 0 && it + 2 <= to } ?: return null
        val inner = text.substring(at + 2, close)
        if (inner.isBlank() || "[[" in inner) return null
        return add(NoteMark.WIKI, at, close + 2, 2, 2)
    }

    private fun code(at: Int, to: Int): Int? {
        val close = text.indexOf('`', at + 1)
        return if (close in at + 2 until to) add(NoteMark.CODE, at, close + 1, 1, 1) else null
    }

    private fun link(at: Int, to: Int): Int? {
        if (at >= lastLink) return null
        val close = bracketEnd(at, to) ?: return null
        if (close + 1 >= to || text[close + 1] != '(' || text.substring(at + 1, close).isBlank()) return null
        val end = parenEnd(close + 2, to) ?: return null
        return if (isAddress(text.substring(close + 2, end))) add(NoteMark.LINK, at, end + 1, 1, end + 1 - close) else null
    }

    private fun bracketEnd(at: Int, to: Int): Int? {
        var depth = 0
        var index = at
        while (index < to) {
            when (text[index]) {
                '\\' -> index++
                '[' -> depth++
                ']' -> if (--depth == 0) return index
            }
            index++
        }
        return null
    }

    private fun parenEnd(from: Int, to: Int): Int? {
        var depth = 0
        for (index in from until to) {
            when {
                text[index].isWhitespace() -> return null
                text[index] == '(' -> depth++
                text[index] == ')' -> if (depth-- == 0) return index
            }
        }
        return null
    }

    private fun isAddress(address: String): Boolean {
        val scheme = SCHEMES.firstOrNull { address.startsWith(it, ignoreCase = true) } ?: return false
        val rest = address.substring(scheme.length)
        return rest.any { it != '/' } && (scheme == "tel:" || rest[0] !in '0'..'9')
    }

    private fun address(at: Int, from: Int, to: Int): Int? {
        if (at > from && text[at - 1].isLetterOrDigit()) return null
        val lead = BARE.firstOrNull { text.startsWith(it, at, ignoreCase = true) } ?: return null
        val host = at + lead.length
        var end = host
        while (end < to && !text[end].isWhitespace() && text[end] !in "<>\"`") end++
        while (end > host && (text[end - 1] in ".,;:!?'*" || closesNothing(at, end))) end--
        if (end <= host || !text[host].isLetterOrDigit()) return null
        if (lead == "www." && '.' !in text.substring(host, end)) return null
        return add(NoteMark.ADDRESS, at, end, 0, 0)
    }

    private fun closesNothing(at: Int, end: Int): Boolean {
        val close = text[end - 1]
        val open = when (close) { ')' -> '('; ']' -> '['; else -> return false }
        val words = text.substring(at, end)
        return words.count { it == close } > words.count { it == open }
    }

    private fun marked(at: Int, from: Int, to: Int, width: Int, mark: NoteMark, inside: Set<NoteMark>): Int? {
        val start = at + width
        if (mark in inside || at > from && text[at - 1].isLetterOrDigit() || start >= to || text[start].isWhitespace()) return null
        val sign = text.substring(at, start)
        var search = start
        while (true) {
            var close = text.indexOf(sign, search).takeIf { it >= 0 && it + width <= to } ?: return null
            if (width == 2) {
                var run = close
                while (run < to && text[run] == sign[0]) run++
                close = run - width
            }
            val after = close + width
            val ends = after == to || !text[after].isLetterOrDigit() && (width == 2 || text[after] != sign[0])
            if (close > start && !text[close - 1].isWhitespace() && ends) {
                add(mark, at, after, width, width)
                read(start, close, inside + mark)
                return after
            }
            search = after
        }
    }

    private fun add(mark: NoteMark, from: Int, until: Int, open: Int, close: Int): Int {
        tokens += NoteToken(mark, from, until, open, close)
        return until
    }

    companion object {
        private val SCHEMES = listOf("http:", "https:", "mailto:", "tel:")
        private val BARE = listOf("http://", "https://", "www.")

        fun tokens(words: String): List<NoteToken> {
            val reader = NoteInlineReader(words)
            var start = 0
            while (start <= words.length) {
                val end = words.indexOf('\n', start).let { if (it < 0) words.length else it }
                reader.lastLink = words.lastIndexOf("](", end - 1).takeIf { it >= start } ?: -1
                reader.read(start, end, emptySet())
                start = end + 1
            }
            return reader.tokens
        }
    }
}

/**
 * A note's markup as the editor shows it: a checklist mark is a round box, and every other mark
 * (a link's brackets, a heading's `#`, bold's stars, code's ticks) is gone, until the caret is inside
 * that token and its source shows to be edited. The source is untouched; the mapping keeps the caret
 * on the character it stands on. A table cell has no [lines] of its own, and with [arrows] a web link
 * leaves the room for the one drawn after it.
 */
internal class NoteMarkup(
    val raw: String,
    private val caret: IntRange = -1..-1,
    lines: Boolean = true,
    arrows: Boolean = false,
) : OffsetMapping {
    private fun reaches(from: Int, until: Int) = caret.first <= until && caret.last >= from

    val tokens: List<NoteToken> = NoteInlineReader.tokens(raw)

    /** Where a `[[Title]]` or `@name` stands. A `#tag` typed in the words stays words: its one chip is in the note's row of tags. */
    val chips: List<IntRange> = tokens.filter { it.mark == NoteMark.WIKI }.map { it.from until it.until } +
        NOTE_AT.findAll(raw).map { it.range }.filter { at ->
            tokens.none { it.mark >= NoteMark.CODE && it.from <= at.last && at.first < it.until }
        }

    private val hidden = tokens.filter { !it.reaches(caret.first, caret.last) }

    val links: List<NoteToken> = tokens.filter { it.mark >= NoteMark.LINK }

    /** The links with their arrow drawn: those the caret is not in. */
    val arrows: List<NoteToken> = if (arrows) hidden.filter { it.mark >= NoteMark.LINK } else emptyList()

    private val checklist = if (!lines) emptyList() else
        NOTE_CHECKLIST_MARK.findAll(raw).filter { !(caret.first > it.range.first && caret.first < it.range.last + 1) }.toList()

    val checks: List<NoteCheck> = checklist.map {
        val indent = it.groupValues[1].length
        NoteCheck(it.range.first + indent, it.groupValues[2] != " ", indent)
    }

    val items: List<NoteItem> = if (!lines) emptyList() else
        NOTE_LIST_MARK.findAll(raw).map { NoteItem(it.range.first, it.groupValues[1].length, it.groupValues[2]) }.toList()

    private val swaps: List<Swap> = (
        checklist.map { Swap(it.range.first, it.range.last + 1, NOTE_CHECK_SLOT) } +
            (if (lines) NOTE_HEADING.findAll(raw) else emptySequence())
                .filter { !reaches(it.range.first, it.range.last + 1) }
                .map { Swap(it.range.first, it.range.first + it.groupValues[1].length, "") } +
            hidden.flatMap { token ->
                val arrow = if (arrows && token.mark >= NoteMark.LINK) NOTE_LINK_SLOT else ""
                listOf(Swap(token.from, token.from + token.open, ""), Swap(token.until - token.close, token.until, arrow))
            }.filter { it.from < it.until || it.shown.isNotEmpty() }
        ).sortedBy { it.from }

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
