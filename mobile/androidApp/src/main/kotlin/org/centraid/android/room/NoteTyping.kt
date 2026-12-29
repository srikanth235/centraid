package org.centraid.android.room

import android.view.inputmethod.InputConnection
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.ui.platform.PlatformTextInputSession
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import centraid.core.v1.RoomNoteFormat
import java.text.BreakIterator

/** How long a key may go unanswered before what was typed after it is written where the caret stood. */
internal const val NOTE_PATIENCE_MS = 2_000L
internal const val NOTE_PATIENCE_STEPS = 20

/** How long nothing is typed before the keyboard is moved to another editor: what it is sending just then is lost. */
internal const val NOTE_LULL_MS = 400L

/**
 * What the keyboard still writes into: the editor that has it, and the words it holds. What stands from [since]
 * to its caret was typed for the place the caret has gone to.
 */
internal data class NoteBuffer(val field: Any, val value: TextFieldValue, val since: Int = value.selection.min) {
    /** The keyboard's words after an edit there, and what the member did in it. */
    fun typed(now: TextFieldValue): Pair<NoteBuffer, List<NoteDone.Typed>> {
        if (value.text == now.text) return copy(value = now) to emptyList()
        val from = value.text.substring(0, value.selection.min)
        val to = now.text.substring(0, now.selection.min)
        val same = from.commonPrefixWith(to).length
        val out = from.drop(same)
        val put = to.drop(same)
        if (out.isEmpty() && put.isEmpty() && value.selection.collapsed) return copy(value = now) to emptyList()
        val away = (since - same).coerceIn(0, out.length)
        val returned = put.indexOf('\n').let { it >= 0 && it == put.lastIndex }
        return copy(value = now, since = if (returned) to.length else minOf(since, same + minOf(away, put.length))) to when {
            returned && put.length > 1 -> listOf(NoteDone.Typed(out, put.dropLast(1), away), NoteDone.Typed("", "\n"))
            else -> listOf(NoteDone.Typed(out, put, away))
        }
    }
}

/** What the member did before the caret stood where it belongs. */
internal sealed interface NoteDone {
    data class Key(val format: RoomNoteFormat) : NoteDone

    /** [put] in the place of [out] before the caret, of which the first [away] letters were typed in the place before. Neither is a Backspace. */
    data class Typed(val out: String, val put: String, val away: Int = 0) : NoteDone {
        /** The words with this written at their caret. A word put right that did not come along stays as it was. */
        fun onto(words: TextFieldValue): TextFieldValue {
            val at = words.selection
            val before = words.text.substring(0, at.min)
            val (from, letters) = when {
                !at.collapsed -> at.min to put
                out.isNotEmpty() && before.endsWith(out) -> at.min - out.length to put
                away < out.length && before.endsWith(out.drop(away)) -> at.min - (out.length - away) to put.drop(away)
                put.isEmpty() -> lastLetter(before) to ""
                else -> at.min to put.drop(out.length)
            }
            return TextFieldValue(words.text.replaceRange(from, at.max, letters), TextRange(from + letters.length))
        }

        private fun lastLetter(words: String): Int = if (words.isEmpty()) 0 else BreakIterator.getCharacterInstance().run {
            setText(words)
            preceding(words.length)
        }
    }
}

/** These words carrying on the word the keyboard is composing in [buffer], when it stands before the caret here too. */
internal fun TextFieldValue.composing(buffer: TextFieldValue): TextFieldValue {
    val at = buffer.composition ?: return this
    val word = buffer.text.substring(at.min, at.max)
    val from = selection.min - word.length
    val same = composition == null && selection.collapsed && at.max == buffer.selection.min && text.regionMatches(from, word, 0, word.length)
    return if (same) copy(composition = TextRange(from, selection.min)) else this
}

/** Draws [shown] while the keyboard's own buffer holds something else, with its caret at [caret]. */
internal data class NoteBuffered(val shown: TextFieldValue, val caret: Int, val drawn: VisualTransformation) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val inner = drawn.filter(shown.annotatedString)
        val place = shown.selection.min
        return TransformedText(
            inner.text,
            object : OffsetMapping {
                override fun originalToTransformed(offset: Int) =
                    inner.offsetMapping.originalToTransformed(if (offset >= caret) place else offset.coerceAtMost(place))

                override fun transformedToOriginal(offset: Int) =
                    inner.offsetMapping.transformedToOriginal(offset).let { if (it >= place) caret else it.coerceAtMost(caret) }
            },
        )
    }
}

/**
 * The keyboard's line into the editor that has it. Words put in through it are the editor's own edit. Given to
 * the editor from outside they would start the keyboard again, and what it was sending just then would be lost.
 */
@OptIn(ExperimentalComposeUiApi::class)
internal class NoteKeyboard : PlatformTextInputInterceptor {
    private var line: InputConnection? = null

    override suspend fun interceptStartInputMethod(request: PlatformTextInputMethodRequest, nextHandler: PlatformTextInputSession): Nothing {
        line = null
        nextHandler.startInputMethod { attributes -> request.createInputConnection(attributes).also { line = it } }
    }

    /** Turns the words [from], which the keyboard holds, into [to]. */
    fun put(from: TextFieldValue, to: TextFieldValue) {
        val line = line ?: return
        if (!line.beginBatchEdit()) return
        val start = from.text.commonPrefixWith(to.text).length
        val end = from.text.drop(start).commonSuffixWith(to.text.drop(start)).length
        line.finishComposingText()
        line.setSelection(start, from.text.length - end)
        line.commitText(to.text.substring(start, to.text.length - end), 1)
        line.setSelection(to.selection.start, to.selection.end)
        to.composition?.let { line.setComposingRegion(it.start, it.end) }
        line.endBatchEdit()
    }
}
