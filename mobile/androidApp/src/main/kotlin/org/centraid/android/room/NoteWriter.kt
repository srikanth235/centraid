package org.centraid.android.room

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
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

    /** The key that opened the core's sheet or picker while the member was writing: what it changes is written on after. */
    private var opening = 0L
    private var covered = false
    var send: (RoomCanvasEvent) -> Unit = {}

    /** Turns the words the keyboard holds into others, without starting it again. */
    var give: (TextFieldValue, TextFieldValue) -> Unit = { _, _ -> }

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
    private var buffer by mutableStateOf<NoteBuffer?>(null)
    private val pending = ArrayDeque<NoteDone>()
    private var replaying = false

    /** The key, or the Return that opened or left a code block, whose answer says where the caret is. */
    var awaited by mutableLongStateOf(0L)
        private set

    /** The caret went to another editor, which has not taken the keyboard yet. */
    var seeking = editing
        private set

    /** Counts what the keyboard did while the caret was on its way: it is moved when that stops. */
    var flowing by mutableIntStateOf(0)
        private set
    private var headed by mutableStateOf(false)

    /** The caret belongs in the title, not at [spot]. */
    var titled by mutableStateOf(false)
        private set

    /** An Undo or Redo without its answer, which says whether the caret goes to the title or the body. */
    private var turning = 0L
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
        if (buffer == null) holder?.let { buffer = NoteBuffer(it, if (it === TITLE) title else entry) }
        val from = spot
        spot = page.spot(at.min, near)
        if (spot != from) seeking = true
        val words = page.words(spot)
        val selection = page.words(at, spot)
        if (entry.text != words || entry.selection != selection) entry = TextFieldValue(words, selection)
    }

    fun retitle(typed: TextFieldValue) {
        if (awaited == 0L && !seeking) {
            if (typed == title) buffer = null
            if (buffer == null) return head(typed)
        }
        hold(TITLE, title, typed)
    }

    private fun head(typed: TextFieldValue) {
        title = noteTitle(typed)
        emit()
    }

    fun titleFocused(focused: Boolean) {
        headed = focused
        if (focused) {
            // A page that opens in the body may give the title the keyboard on the way there.
            titled = !seeking || asked > 0
            holds(TITLE)
        } else if (holder === TITLE) {
            holder = null
            titled = false
        }
    }

    val titleBuffer: TextFieldValue get() = buffered(TITLE) ?: title

    /** What the keyboard holds in an editor, when it is not what the page shows there. */
    fun buffered(field: Any): TextFieldValue? = buffer?.takeIf { it.field == field }?.value

    /** The editor at [here] is drawn. */
    fun drew(here: NoteSpot, field: Any) {
        if (!titled && here == spot) settle(field, entry)
    }

    fun drewTitle() {
        if (titled) settle(TITLE, title)
    }

    /**
     * Gives the keyboard the page's words in a pause. While it is typing they would cross with its own, and a word
     * it is composing it sends again as a whole.
     */
    private fun settle(field: Any, words: TextFieldValue) {
        val held = buffer ?: return
        if (awaited != 0L || flowing > 0 || held.value.composition != null || holder != null && holder != field) return
        buffer = null
        if (held.field == field && held.value != words) give(held.value, words)
    }

    private fun holds(field: Any) {
        holder = field
        if (buffer?.field != field) buffer = null
        sought()
    }

    fun sought() {
        seeking = false
        flowing = 0
    }

    /**
     * What is typed from now on is for where the caret goes. The keyboard starts on an empty page, or it would
     * take the words before the key for the start of the next word. One that is composing goes on with its word,
     * unless the key [ends] it.
     */
    private fun movesOn(ends: Boolean = false) {
        val held = buffer ?: holder?.let { NoteBuffer(it, if (it === TITLE) title else entry) } ?: return
        if (held.value.composition != null && !ends) {
            buffer = held.copy(since = held.value.selection.min)
        } else {
            buffer = NoteBuffer(held.field, TextFieldValue())
            if (held.value.text.isNotEmpty()) give(held.value, TextFieldValue())
        }
    }

    /** A key of the keyboard's own, which letters may follow at once. Those after a held key are there already. */
    private fun pressed() {
        if (!replaying) movesOn()
        flowing++
    }

    private fun ask(title: Boolean = false) {
        titled = title
        asked++
        seeking = true
    }

    /** The core did not answer in time. */
    fun goOn() {
        awaited = 0L
        replay()
    }

    private fun hold(field: Any, shown: TextFieldValue, incoming: TextFieldValue) {
        val (held, done) = (buffer?.takeIf { it.field == field } ?: NoteBuffer(field, shown)).typed(incoming)
        buffer = held
        if (done.isNotEmpty()) flowing++
        pending += done
        replay()
    }

    private fun replay() {
        replaying = true
        while (awaited == 0L) {
            when (val done = pending.removeFirstOrNull() ?: break) {
                is NoteDone.Key -> act(done.format)
                is NoteDone.Typed -> if (titled) {
                    head(done.onto(title))
                } else {
                    val back = done.put.isEmpty() && entry.selection.collapsed && entry.selection.min == 0
                    if (!back) put(done.onto(entry)) else backspaces(spot)
                }
            }
        }
        replaying = false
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
        movesOn()
        lookForTrigger(afterEdit = false)
        opening = 0L
        editing = true
        ask()
    }

    /** The keyboard's Next, from the title to the body. */
    fun leaveTitle() {
        write(0)
        flowing++
    }

    fun begin() {
        editing = true
    }

    fun writeBelow() {
        if (page.endsInWords) write(page.body.length) else format(RoomNoteFormat.ROOM_NOTE_FORMAT_WRITE_BELOW)
    }

    /** What the keyboard now holds in the editor at [here]. It is written at the caret, wherever that has gone since. */
    fun take(here: NoteSpot, incoming: TextFieldValue, field: Any = here) {
        if (here == spot && awaited == 0L && incoming == entry) {
            buffer = null
            return
        }
        val shown = if (here == spot) entry else TextFieldValue(page.words(here))
        val before = buffer?.takeIf { it.field == field }?.value ?: shown
        if (awaited != 0L || here != spot || before.text != entry.text) return hold(field, shown, incoming)
        buffer = NoteBuffer(field, incoming)
        put(incoming)
        if (entry == incoming && awaited == 0L) buffer = null
    }

    /** The words at the caret, or the key a Return or a Backspace there stands for. */
    private fun put(incoming: TextFieldValue) {
        val here = spot
        val kind = page.kind(here)
        val typedReturn = incoming.text.getOrNull(incoming.selection.min - 1) == '\n' &&
            incoming.text.removeRange(incoming.selection.min - 1, incoming.selection.min) == entry.text.removeRange(entry.selection.min, entry.selection.max)
        if (kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE && typedReturn) {
            pressed()
            return act(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL)
        }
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
        val sent = emit()
        if (sent != null && typedReturn && page.opensOrLeavesCode(here, next.selection.min)) {
            pressed()
            awaited = sent
        }
        if (next.composition == null) lookForTrigger(afterEdit = edited)
    }

    /** Backspace with nothing before the caret: the table, code or picture above is the core's to join or remove. */
    fun backspaces(here: NoteSpot, field: Any = here): Boolean {
        val held = buffer?.takeIf { it.field == field && (awaited != 0L || it.value.text != entry.text) }?.value
        if (held != null) {
            if (!held.selection.collapsed || held.selection.min > 0) return false
            pending += NoteDone.Typed("", "")
            replay()
            return true
        }
        val empty = page.kind(here) == RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE && entry.text.isEmpty()
        if (here != spot || !entry.selection.collapsed || !empty && (entry.selection.min > 0 || !page.joinsAbove(here, 0))) return false
        back(here)
        return true
    }

    private fun back(here: NoteSpot) {
        pressed()
        format(RoomNoteFormat.ROOM_NOTE_FORMAT_BACK, page.place(TextRange.Zero, here))
    }

    fun typed(format: RoomNoteFormat) {
        format(format)
        flowing++
    }

    fun toggle(here: NoteSpot, check: NoteCheck) {
        if (awaited != 0L) return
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
        movesOn(ends = format.turns())
        if (awaited != 0L) pending += NoteDone.Key(format) else act(format)
    }

    private fun act(format: RoomNoteFormat) {
        val (here, selection) = acting
        format(format, page.place(selection, here))
    }

    private fun format(format: RoomNoteFormat, at: TextRange) {
        if (readOnly) return
        val key = state.format(format, at)
        send(RoomCanvasEvent(selector_id = selectorId, note_format = key))
        if (format == RoomNoteFormat.ROOM_NOTE_FORMAT_LINK || format == RoomNoteFormat.ROOM_NOTE_FORMAT_INSERT_PHOTO) {
            opening = if (editing) key.seq else 0L
            return
        }
        stand(at, near = spot)
        awaited = key.seq
        if (format.turns()) {
            turning = key.seq
        } else {
            editing = true
            ask()
        }
    }

    /** Only [field], the editor that has the keyboard, can end the writing: a new one says it is not focused as it appears. */
    fun focusChanged(here: NoteSpot, kind: RoomNotePartKind, field: Any, focused: Boolean) {
        if (focused) {
            holds(field)
            titled = false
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

    /**
     * Takes the core's answer, or keeps what is being written and only reads the parts again. [covered] while
     * a sheet or a picker of the core's is over the page.
     */
    fun answer(editor: RoomNoteEditor, covered: Boolean = false) {
        if (state.takes(editor, writing)) {
            val old = page.body
            val before = selection
            val retitled = title.text != editor.title
            page = NotePage(editor)
            if (retitled) title = TextFieldValue(editor.title, TextRange(caretAfterRemoteBody(title.text, editor.title)))
            val given = selected(editor)
            stand(given ?: if (old == editor.body) before else TextRange(caretAfterRemoteBody(old, editor.body)))
            if (opening != 0L && old != editor.body) {
                opening = 0L
                editing = true
                ask()
            }
            if (turning != 0L) {
                if (old != editor.body) {
                    editing = true
                    ask()
                } else if (retitled && holder !== TITLE) {
                    ask(title = true)
                }
            }
            if (!readOnly) lookForTrigger(afterEdit = false)
        } else if (page.body == editor.body && page.parts != editor.parts) {
            val at = selection
            page = page.read(editor.parts)
            stand(at, near = spot)
        }
        if (editor.accepted_seq > opening || this.covered && !covered) opening = 0L
        if (editor.accepted_seq >= turning) turning = 0L
        this.covered = covered
        if (awaited != 0L && editor.accepted_seq >= awaited) awaited = 0L
        if (pending.isNotEmpty()) flowing++
        replay()
    }

    private fun emit(): Long? = state.onEdit(title.text, TextFieldValue(page.body, selection))?.let { edit ->
        send(RoomCanvasEvent(selector_id = selectorId, note_edit = edit))
        edit.seq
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

    private fun RoomNoteFormat.turns() = this == RoomNoteFormat.ROOM_NOTE_FORMAT_UNDO || this == RoomNoteFormat.ROOM_NOTE_FORMAT_REDO

    private companion object {
        val TITLE = Any()
    }
}

internal data class DetectedNoteTrigger(
    val trigger: String,
    val query: String,
)
