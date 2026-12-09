package dev.centraid.android.room

import androidx.compose.ui.text.input.OffsetMapping

/** A run of the source drawn as something else: `[from, until)` shows as [shown]. */
private class Swap(val from: Int, val until: Int, val shown: String)

private val CHECKLIST_MARK = Regex("(?m)^- \\[([ xX])] ")
private val WIKI_BRACKETS = Regex("\\[\\[([^\\]\n]+)]]")

/**
 * A note's markup as the editor shows it: a checklist mark is a round box and a link's brackets are
 * gone. The source is untouched; the mapping keeps the caret on the character it stands on.
 */
internal class NoteMarkup(val raw: String) : OffsetMapping {
    private val swaps: List<Swap> = (
        CHECKLIST_MARK.findAll(raw).map { Swap(it.range.first, it.range.last + 1, if (it.groupValues[1] == " ") "○ " else "◉ ") } +
            WIKI_BRACKETS.findAll(raw).flatMap {
                sequenceOf(Swap(it.range.first, it.range.first + 2, ""), Swap(it.range.last - 1, it.range.last + 1, ""))
            }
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
