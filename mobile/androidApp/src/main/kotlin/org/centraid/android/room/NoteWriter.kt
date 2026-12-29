package org.centraid.android.room

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomNoteEdited
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteFormatted
import centraid.core.v1.RoomNotePartKind
import centraid.core.v1.RoomNoteTriggered

internal class NoteEditorState(editor: RoomNoteEditor) {
    private var lastSentSeq = editor.accepted_seq
    private var rev = editor.rev
    private var title = editor.title
    private var body = editor.body

    /** A key the core has not answered yet. It may move the caret and leave the words as they were. */
    private var formatting = false

    fun onEdit(nextTitle: String, nextBody: TextFieldValue): RoomNoteEdited? {
        if (nextTitle == title && nextBody.text == body) return null
        title = nextTitle
        body = nextBody.text
        formatting = false
        lastSentSeq += 1L
        return RoomNoteEdited(
            title = title,
            body = body,
            seq = lastSentSeq,
            rev = rev,
            caret = nextBody.selection.min,
        )
    }

    fun format(format: RoomNoteFormat, selection: TextRange): RoomNoteFormatted {
        formatting = true
        lastSentSeq += 1L
        return RoomNoteFormatted(format = format, start = selection.min, end = selection.max, seq = lastSentSeq, rev = rev)
    }

    /**
     * Whether the page now shows the core's words: never an answer to an earlier edit, and never a change
     * from outside while the member is writing.
     */
    fun takes(editor: RoomNoteEditor, writing: Boolean): Boolean {
        if (editor.accepted_seq < lastSentSeq || (writing && editor.rev != rev)) return false
        if (!formatting && editor.rev == rev && editor.title == title && editor.body == body) return false
        lastSentSeq = editor.accepted_seq
        rev = editor.rev
        title = editor.title
        body = editor.body
        formatting = false
        return true
    }
}

/** What the member writes on the page: which editor holds the caret, the words in it, and what the core is told. */
internal class NoteWriter(editor: RoomNoteEditor, private val selectorId: String) {
    private val state = NoteEditorState(editor)

    /** The member was writing when the core's own sheet or picker opened over the page. */
    private var resumes = false
    var send: (RoomCanvasEvent) -> Unit = {}

    var page by mutableStateOf(NotePage(editor))
        private set
    var spot by mutableStateOf(NoteSpot(0))
        private set

    /** The words at [spot], with the selection and what the keyboard is composing. */
    var entry by mutableStateOf(TextFieldValue())
        private set
    var title by mutableStateOf(TextFieldValue(editor.title, TextRange(editor.title.length)))
        private set

    /** The editors stand in place of the drawn words. */
    var editing by mutableStateOf(editor.focused || editor.body_only || editor.body.isEmpty())
        private set

    private var holder: Any? = null
    private var headed by mutableStateOf(false)
    val writing: Boolean get() = headed || focused

    /** One of the editors has the keyboard. */
    var focused by mutableStateOf(false)
        private set

    /** Counts the times the caret was put somewhere, so the editor there takes the keyboard again. */
    var asked by mutableIntStateOf(0)
        private set
    var trigger by mutableStateOf<DetectedNoteTrigger?>(null)
        private set

    private val continuesLists = !editor.body_only
    private val readOnly = editor.read_only

    init {
        stand(selected(editor) ?: TextRange(page.end))
    }

    val selection: TextRange get() = page.place(entry.selection, spot)

    private fun selected(editor: RoomNoteEditor): TextRange? = editor.caret?.let { caret ->
        val start = caret.coerceIn(0, editor.body.length)
        TextRange(start, (editor.caret_end ?: caret).coerceIn(start, editor.body.length))
    }

    private fun stand(at: TextRange, near: NoteSpot? = null) {
        spot = page.spot(at.min, near)
        val words = page.words(spot)
        val selection = page.words(at, spot)
        if (entry.text != words || entry.selection != selection) entry = TextFieldValue(words, selection)
    }

    fun retitle(typed: TextFieldValue) {
        title = noteTitle(typed)
        emit()
    }

    fun titleFocused(focused: Boolean) {
        headed = focused
    }

    /** Puts the caret at a place in the body: [row] and [column] tell apart two empty cells that share one. */
    fun write(at: Int, row: Int = 0, column: Int = 0) = write(at, page.spot(at).copy(row = row, column = column))

    /** Puts the caret in a cell, after [within] of the characters drawn there or at its end. */
    fun write(cell: NoteSpot, within: Int?) {
        val held = page.cell(cell) ?: return
        val words = if (within == null) held.text.length else noteOffsetAt(held.text, 0, held.spans.firstOrNull()?.text.orEmpty(), within)
        write(page.place(TextRange(words), cell).start, cell)
    }

    private fun write(at: Int, near: NoteSpot) {
        stand(TextRange(at), near)
        lookForTrigger(afterEdit = false)
        resumes = false
        editing = true
        asked++
    }

    fun begin() {
        editing = true
    }

    fun writeBelow() {
        if (page.endsInWords) write(page.body.length) else format(RoomNoteFormat.ROOM_NOTE_FORMAT_WRITE_BELOW)
    }

    /** What the editor at [here] now holds, or the key a Return or a Backspace there stands for. */
    fun take(here: NoteSpot, incoming: TextFieldValue) {
        if (here != spot) return
        val kind = page.kind(here)
        val returned = incoming.text.getOrNull(incoming.selection.min - 1) == '\n' &&
            incoming.text.removeRange(incoming.selection.min - 1, incoming.selection.min) == entry.text.removeRange(entry.selection.min, entry.selection.max)
        if (kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE && returned) return format(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL)
        val joined = entry.selection == TextRange(1) && incoming.text == entry.text.drop(1)
        if (joined && page.joinsAbove(here, 1)) return back(here)

        val next = when (kind) {
            RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT -> if (continuesLists) continueNoteList(entry, incoming) else incoming
            RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE -> noteTitle(incoming)
            else -> incoming
        }
        val edited = next.text != entry.text
        entry = next
        if (edited) page = page.write(next.text, here)
        emit()
        if (next.composition == null) lookForTrigger(afterEdit = edited)
    }

    /** Backspace with nothing before the caret: the table, code or picture above is the core's to join or remove. */
    fun backspaces(here: NoteSpot): Boolean {
        val empty = page.kind(here) == RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE && entry.text.isEmpty()
        if (here != spot || !entry.selection.collapsed || !empty && (entry.selection.min > 0 || !page.joinsAbove(here, 0))) return false
        back(here)
        return true
    }

    private fun back(here: NoteSpot) = format(RoomNoteFormat.ROOM_NOTE_FORMAT_BACK, page.place(TextRange.Zero, here))

    fun toggle(here: NoteSpot, check: NoteCheck) {
        val words = page.words(here)
        val box = check.from + 3
        val flipped = words.replaceRange(box, box + 1, if (check.checked) " " else "x")
        page = page.write(flipped, here)
        if (here == spot) entry = entry.copy(text = flipped)
        emit()
    }

    /** Where a key acts: at the caret, or at the end of the words when a table or code was last written in and is no longer. */
    val acting: Pair<NoteSpot, TextRange>
        get() = if (editing || page.kind(spot) == RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT) spot to entry.selection
        else page.spot(page.end).let { it to page.words(TextRange(page.end), it) }

    fun format(format: RoomNoteFormat) {
        val (here, selection) = acting
        format(format, page.place(selection, here))
    }

    private fun format(format: RoomNoteFormat, at: TextRange) {
        if (readOnly) return
        send(RoomCanvasEvent(selector_id = selectorId, note_format = state.format(format, at)))
        if (format == RoomNoteFormat.ROOM_NOTE_FORMAT_LINK || format == RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_PHOTO) {
            resumes = editing
            return
        }
        stand(at, near = spot)
        editing = true
        asked++
    }

    /** Only [field], the editor that has the keyboard, can end the writing: a new one says it is not focused as it appears. */
    fun focusChanged(here: NoteSpot, kind: RoomNotePartKind, field: Any, focused: Boolean) {
        if (focused) {
            holder = field
            if (here != spot) {
                spot = here
                entry = TextFieldValue(page.words(here))
            }
            this.focused = true
            editing = true
        } else if (holder === field && here == spot && page.kind(here) == kind) {
            holder = null
            this.focused = false
            editing = false
        }
    }

    /** Takes the core's answer, or keeps what is being written and only reads the parts again. */
    fun answer(editor: RoomNoteEditor) {
        if (state.takes(editor, writing)) {
            val old = page.body
            val before = selection
            page = NotePage(editor)
            if (title.text != editor.title) {
                title = TextFieldValue(editor.title, TextRange(title.selection.start.coerceAtMost(editor.title.length)))
            }
            val given = selected(editor)
            stand(given ?: if (old == editor.body) before else TextRange(caretAfterRemoteBody(old, editor.body)))
            if (resumes && old != editor.body) {
                resumes = false
                editing = true
                asked++
            }
            if (!readOnly) lookForTrigger(afterEdit = false)
        } else if (page.body == editor.body && page.parts != editor.parts) {
            val at = selection
            page = page.read(editor.parts)
            stand(at, near = spot)
        }
    }

    private fun emit() {
        val edit = state.onEdit(title.text, TextFieldValue(page.body, selection)) ?: return
        send(RoomCanvasEvent(selector_id = selectorId, note_edit = edit))
    }

    private fun lookForTrigger(afterEdit: Boolean) {
        val detected = if (page.kind(spot) == RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE) null else detectNoteTrigger(entry.text, entry.selection.min)
        // An edit closes the core's sheet, so an open trigger is sent again after every edit.
        if (detected == trigger && !(afterEdit && detected != null)) return
        trigger = detected
        send(
            RoomCanvasEvent(
                selector_id = selectorId,
                note_trigger = RoomNoteTriggered(trigger = detected?.trigger.orEmpty(), query = detected?.query.orEmpty()),
            ),
        )
    }
}

internal data class DetectedNoteTrigger(
    val trigger: String,
    val query: String,
)
