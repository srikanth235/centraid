package org.centraid.android.room

import androidx.compose.foundation.ScrollState
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.TextStyle
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNotePartKind
import org.centraid.android.kit.bandGround
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.text.ParagraphStyle
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextIndent
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichSpanKind
import org.centraid.android.theme.centraidColor
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import androidx.compose.ui.unit.Dp
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import org.centraid.android.kit.kitCard
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.rememberTextMeasurer
import centraid.core.v1.RoomAutosave
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomNoteMentionSuggest
import kotlinx.coroutines.delay
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitLink
import org.centraid.android.kit.KitPillButton
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.theme.centraidDark
import org.centraid.android.kit.kitTextStyle
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.ui.platform.LocalView

/** A sheet or a picker the page asked for is over it, and may still change its words. */
internal val LocalPageCovered = compositionLocalOf { false }

internal fun detectNoteTrigger(body: String, cursor: Int): DetectedNoteTrigger? {
    val pos = cursor.coerceIn(0, body.length)
    val prefix = body.substring(0, pos)
    val lineStart = prefix.lastIndexOf('\n') + 1
    val line = prefix.substring(lineStart)

    val wikiIdx = line.lastIndexOf("[[")
    if (wikiIdx >= 0) {
        val after = line.substring(wikiIdx + 2)
        if (after.length <= 64 && '[' !in after && ']' !in after) {
            // A pick replaces only the typed prefix. Do not open suggestions inside a complete link.
            val rest = body.substring(pos).takeWhile { it != '\n' && it != '[' }
            if ("]]" !in rest) return DetectedNoteTrigger(trigger = "[[", query = after)
        }
    }

    val hashIdx = line.lastIndexOf('#')
    if (hashIdx >= 0 && (hashIdx == 0 || line[hashIdx - 1].isWhitespace() || line[hashIdx - 1] == '(' || line[hashIdx - 1] == ',')) {
        val after = line.substring(hashIdx + 1)
        if (after.length <= 60 && after.all { it.isLetterOrDigit() || it == '_' || it == '-' || it == '/' } &&
            (after.isEmpty() || after[0].isLetter() || after[0] == '_')
        ) {
            return DetectedNoteTrigger(trigger = "#", query = after)
        }
    }

    val atIdx = line.lastIndexOf('@')
    if (atIdx >= 0 && (atIdx == 0 || line[atIdx - 1].isWhitespace())) {
        val after = line.substring(atIdx + 1)
        if (after.length <= 32 && after.none { it in ".,;:[]@" }) {
            return DetectedNoteTrigger(trigger = "@", query = after)
        }
    }
    return null
}

internal fun caretAfterRemoteBody(oldBody: String, newBody: String): Int {
    val shorter = minOf(oldBody.length, newBody.length)
    var prefix = 0
    while (prefix < shorter && oldBody[prefix] == newBody[prefix]) prefix++
    var suffix = 0
    while (suffix < shorter - prefix &&
        oldBody[oldBody.length - 1 - suffix] == newBody[newBody.length - 1 - suffix]
    ) {
        suffix++
    }
    return newBody.length - suffix
}

@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun NoteEditorCanvas(
    editor: RoomNoteEditor,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val selectorId = editor.selector_id.ifEmpty { "note_editor" }
    val bodyOnly = editor.body_only
    val writer = remember(selectorId) { NoteWriter(editor, selectorId) }
    val keyboard = remember(selectorId) { NoteKeyboard() }
    SideEffect {
        writer.send = onCanvas
        writer.give = keyboard::put
    }
    val focusManager = LocalFocusManager.current
    val places = remember(selectorId) { ProsePlaces() }
    val scroll = rememberScrollState()
    val focus = remember(selectorId) { FocusRequester() }
    val titleFocus = remember(selectorId) { FocusRequester() }
    // A reply can still describe the old caret when the member resumes writing elsewhere.
    val activeSuggestions = editor.suggest?.takeIf {
        writer.focused && !editor.read_only && it.trigger == writer.trigger?.trigger &&
            it.query == writer.trigger?.query && suggestionListOpen(it)
    }
    LaunchedEffect(selectorId, editor.focused) {
        if (editor.focused && !editor.read_only) writer.begin()
    }
    LaunchedEffect(selectorId, writer.editing, writer.titled, writer.asked, writer.spot, writer.page.kind(writer.spot), writer.flowing) {
        if ((writer.editing || writer.titled) && !editor.read_only) {
            if (writer.flowing > 0) delay(NOTE_LULL_MS) else withFrameNanos { }
            runCatching { (if (writer.titled) titleFocus else focus).requestFocus() }
            writer.sought()
        }
    }
    val covered = LocalPageCovered.current
    LaunchedEffect(editor, writer.writing, covered) { writer.answer(editor, covered) }
    LaunchedEffect(selectorId, writer.awaited) {
        if (writer.awaited != 0L) {
            // In steps, so that a page held up itself still reads an answer that came meanwhile.
            repeat(NOTE_PATIENCE_STEPS) { delay(NOTE_PATIENCE_MS / NOTE_PATIENCE_STEPS) }
            writer.goOn()
        }
    }

    fun writeAt(point: Offset?) {
        val tap = point?.let { places.hit(it, editor.rich, writer.page) }
        places.tap = tap
        if (tap == null) writer.writeBelow() else writer.write(tap.offset, tap.at.row, tap.at.column)
    }

    val accent = appAccent()
    val shownHistory = LocalNoteHistory.current
    val history = editor.undo?.let { undo -> editor.redo?.let { redo -> NoteHistory(undo, redo, writer::format) } }?.takeIf { writer.writing && !editor.read_only }
    SideEffect { shownHistory.value = history }
    DisposableEffect(shownHistory) { onDispose { shownHistory.value = null } }

    InterceptPlatformTextInput(keyboard) { Column(
        modifier
            .fillMaxWidth()
            .onPreviewKeyEvent { !editor.read_only && historyKey(it, writer::typed) }
            .testTag(selectorId),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        FillScroll(
            state = scroll,
            page = Modifier
                .onGloballyPositioned { places.page = it }
                .pointerInput(selectorId, editor.read_only) {
                    if (editor.read_only) return@pointerInput
                    detectTapGestures { point ->
                        if (places.point(places.page, point)?.let(places::isBelow) == true) writer.writeBelow()
                    }
                },
        ) {
            editor.autosave?.let { autosave ->
                NoteAutosaveStrip(autosave = autosave, onTap = {
                    focusManager.clearFocus()
                    onTap(it)
                })
            }

            NoteEditorContext(editor.chips)
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (editor.read_only) {
                    if (!bodyOnly && editor.title.isNotEmpty()) {
                        KitText(
                            text = editor.title,
                            rung = KitType.Hero,
                            color = Surface.ink,
                            modifier = Modifier
                                .testTag("$selectorId-title")
                                .semantics { heading() },
                        )
                    }
                    NoteByline(editor.byline, editor.starred)
                    NoteEditorTags(editor.tags, onTap, onChange)
                    NoteEditorDetails(editor.details, onTap, onChange)
                    if (editor.rich.isNotEmpty()) {
                        CompositionLocalProvider(LocalTableBleed provides KitGeometry.GUTTER) { RoomRichText(editor.rich, onTap) }
                    } else {
                        KitText(editor.body, KitType.Row, Surface.ink)
                    }
                } else {
                    if (!bodyOnly) {
                        Box(Modifier.fillMaxWidth()) {
                            val still = writer.flowing == 0
                            SideEffect { if (still) writer.drewTitle() }
                            if (writer.title.text.isEmpty()) {
                                KitText(KitWords.NOTE_EDITOR_TITLE, KitType.Hero, Surface.meta)
                            }
                            BasicTextField(
                                value = writer.titleBuffer,
                                visualTransformation = writer.titleBuffer.let {
                                    if (it.text == writer.title.text) VisualTransformation.None
                                    else NoteBuffered(writer.title, it.selection.min, VisualTransformation.None)
                                },
                                onValueChange = writer::retitle,
                                singleLine = true,
                                textStyle = kitTextStyle(KitType.Hero).copy(color = Surface.ink),
                                cursorBrush = SolidColor(accent.fill),
                                keyboardOptions = KeyboardOptions(
                                    capitalization = KeyboardCapitalization.Sentences,
                                    imeAction = ImeAction.Next,
                                ),
                                keyboardActions = KeyboardActions(onNext = { writer.leaveTitle() }),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .focusRequester(titleFocus)
                                    .onFocusChanged { writer.titleFocused(it.isFocused) }
                                    .testTag("$selectorId-title")
                                    .semantics { contentDescription = KitWords.NOTE_EDITOR_TITLE },
                            )
                        }
                    }

                    NoteByline(editor.byline, editor.starred)
                    NoteEditorTags(editor.tags, onTap, onChange)
                    NoteEditorDetails(editor.details, onTap, onChange)
                    if (!writer.editing && editor.body.isNotEmpty() && editor.rich.isNotEmpty() && writer.page.body == editor.body) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .onGloballyPositioned { places.prose = it }
                                .pointerInput(selectorId, editor.rich) {
                                    detectTapGestures { point -> writeAt(places.point(places.prose, point)) }
                                }
                                .semantics {
                                    onClick {
                                        writeAt(null)
                                        true
                                    }
                                }
                                .testTag("$selectorId-rendered"),
                        ) {
                            CompositionLocalProvider(LocalTableBleed provides KitGeometry.GUTTER) { RoomRichText(editor.rich, onTap, places = places) }
                        }
                    } else {
                        val paper = if (bodyOnly) {
                            Modifier.kitCard().padding(horizontal = KitGeometry.CARD_INSET, vertical = 16.dp)
                        } else {
                            Modifier
                        }
                        Box(Modifier.fillMaxWidth().then(paper).heightIn(min = 140.dp)) {
                            Column(Modifier.fillMaxWidth().onGloballyPositioned { places.prose = it }) {
                                CompositionLocalProvider(LocalTableBleed provides if (bodyOnly) KitGeometry.CARD_INSET else KitGeometry.GUTTER) {
                                    NoteParts(writer, editor, NoteDesk(selectorId, places, scroll, focus, activeSuggestions), onTap)
                                }
                            }
                        }
                    }
                }
            }

            if (editor.assets.isNotEmpty()) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .testTag("$selectorId-assets"),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    editor.assets.forEach { asset ->
                        RoomMediaBlock(media = asset, onTap = onTap)
                    }
                }
            }
        }

        if (noteMissingShown(editor, writer.selection.min, activeSuggestions != null)) {
            Row(
                Modifier.fillMaxWidth().background(Surface.card).padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp).testTag("$selectorId-missing"),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitText(editor.missing_label, KitType.Meta, Surface.meta, Modifier.weight(1f))
                editor.missing_action?.let { action ->
                    KitPillButton(action.label, onPress = { onTap(action.selector_id) }, testTag = action.selector_id, enabled = action.enabled)
                }
            }
        }
        if (!editor.read_only) {
            val toolbarHeight = LocalPageToolbarHeight.current
            DisposableEffect(toolbarHeight) { onDispose { toolbarHeight.intValue = 0 } }
            val (here, selection) = writer.acting
            NoteToolbar(
                keys = editor.keys,
                standing = remember(writer.page, here, selection) { NoteStanding(writer.page, here, selection) },
                tag = selectorId,
                modifier = Modifier.onSizeChanged { toolbarHeight.intValue = it.height },
                onFormat = writer::format,
            )
        }
    } }
}

/** What every editor on the page shares. */
private class NoteDesk(
    val tag: String,
    val places: ProsePlaces,
    val scroll: ScrollState,
    val focus: FocusRequester,
    val suggestions: RoomNoteMentionSuggest?,
)

private fun NotePage.words(part: Int) = words(NoteSpot(part))

private fun NotePage.isText(part: Int) = parts[part].kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT

/** The room above a part, so that it stands where reading draws it. The empty line a text ends in is [trimmed] unless the caret is on it. */
private fun NotePage.gapAbove(part: Int, trimmed: Boolean): Dp = when {
    part == 0 -> 0.dp
    trimmed -> NOTE_STACK_GAP * 2
    isText(part) && words(part).let { it.isEmpty() || it[0] == '\n' } -> NOTE_STACK_GAP
    isText(part - 1) && words(part - 1).let { it.isEmpty() || it.last() == '\n' } -> NOTE_STACK_GAP
    else -> NOTE_STACK_GAP * 3
}

@Composable
private fun NoteParts(writer: NoteWriter, editor: RoomNoteEditor, desk: NoteDesk, onTap: (String) -> Unit) {
    val page = writer.page
    val paint = notePaint(editor.rich)
    val label = if (editor.body_only) KitWords.DOC_EDITOR_BODY else KitWords.NOTE_EDITOR_BODY
    fun trims(part: Int): Boolean {
        if (part !in 0 until page.parts.lastIndex || !page.isText(part)) return false
        val words = page.words(part)
        return words.endsWith('\n') && !(writer.editing && writer.spot.part == part && writer.entry.selection.max == words.length)
    }
    page.parts.forEachIndexed { index, part ->
        Box(Modifier.fillMaxWidth().padding(top = page.gapAbove(index, trims(index - 1)))) {
            val table = part.table
            val code = part.code
            val picture = part.picture
            val here = NoteSpot(index)
            when {
                table != null -> {
                    val spot = writer.spot.takeIf { it.part == index && writer.editing }
                    val words = writer.entry
                    val written = if (spot == null) "" else NoteMarkup(words.text, words.selection.min..words.selection.max, lines = false).shown
                    RichTable(
                        table, onTap, writing = spot, written = written,
                        onCell = { row, column, within -> writer.write(NoteSpot(index, row, column), within) },
                    ) { room ->
                        val cell = spot ?: return@RichTable
                        NoteWords(
                            writer, cell, part.kind, desk, paint, cellTextStyle(cell.row == 0, table.aligns.getOrNull(cell.column)),
                            page.heading(cell).ifEmpty { label }, onTap, room,
                        )
                    }
                }
                code != null -> RichCode(code, onTap) { room -> NoteWords(writer, here, part.kind, desk, paint, codeTextStyle(), code.label, onTap, room) }
                picture != null -> RichPicture(picture, onTap)
                else -> {
                    if (page.body.isEmpty()) KitText(KitWords.NOTE_EDITOR_BODY_HINT, KitType.Row, Surface.meta)
                    NoteWords(writer, here, part.kind, desk, paint, kitTextStyle(KitType.Row), label, onTap, Modifier.fillMaxWidth(), trims(index))
                }
            }
        }
    }
}

/** One of the page's native editors. */
@Composable
private fun NoteWords(
    writer: NoteWriter,
    here: NoteSpot,
    kind: RoomNotePartKind,
    desk: NoteDesk,
    paint: NotePaint,
    style: TextStyle,
    label: String,
    onTap: (String) -> Unit,
    modifier: Modifier,
    trimmed: Boolean = false,
) {
    val text = kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_TEXT
    val code = kind == RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE
    val active = writer.spot == here
    val value = if (active) writer.entry else TextFieldValue(writer.page.words(here))
    val caret = if (active && writer.editing) value.selection.min..value.selection.max else -1..-1
    val markup = remember(value.text, caret, text) { NoteMarkup(value.text, caret, lines = text, arrows = true) }
    val shown = if (code) value.text else markup.shown
    val place = if (code) value.selection.min else markup.originalToTransformed(value.selection.min)
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val reveal = remember { BringIntoViewRequester() }
    val field = remember { Any() }
    val typed = writer.buffered(field) ?: value
    fun cursor() = layout?.let { it.getCursorRect(place.coerceIn(0, it.layoutInput.text.length)) }
    if (active && writer.editing) {
        LaunchedEffect(layout, place, desk.suggestions != null) { cursor()?.let { reveal.bringIntoView(it.inflate(24f)) } }
    }

    val density = LocalDensity.current
    val measurer = rememberTextMeasurer()
    val transformation = remember(kind, paint, caret, density, style, measurer) {
        when {
            code -> VisualTransformation.None
            text -> MarkdownHighlightTransformation(
                paint.ink, paint.meta, paint.chips, paint.codeBg, caret, density, style.fontSize, style.lineHeight,
            ) { measurer.measure(it, style).size.width }
            else -> NoteCellTransformation(paint, caret)
        }
    }
    val accent = appAccent()
    val drawn = when {
        code -> Modifier
        text -> Modifier
            .notePills(markup, { layout }, paint.chips)
            .noteMarks(markup) { layout }
            .noteListMarks(markup, { layout }, paint.meta, remember(density, style, measurer) { measurer.measure("•", style).size.width })
            .noteCheckBoxes(markup, { layout }, Surface.stroke, accent.fill, centraidColor("onAccent")) { writer.toggle(here, it) }
        else -> Modifier.notePills(markup, { layout }, paint.chips).noteMarks(markup) { layout }
    }
    Box(
        modifier
            .layout { measurable, constraints ->
                val placed = measurable.measure(constraints)
                val last = layout?.takeIf { trimmed }?.let { it.getLineBottom(it.lineCount - 1) - it.getLineTop(it.lineCount - 1) } ?: 0f
                layout(placed.width, (placed.height - last.toInt()).coerceAtLeast(0)) { placed.place(0, 0) }
            }
            .bringIntoViewRequester(reveal),
        propagateMinConstraints = true,
    ) {
        val still = active && !writer.titled && writer.flowing == 0
        SideEffect {
            // A table is composed while it is measured, too early to take the keyboard.
            if (still && writer.editing && writer.seeking && kind != RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE) {
                runCatching { desk.focus.requestFocus() }
            }
            writer.drew(here, field)
        }
        if (active && desk.suggestions != null) NoteSuggestionAtCaret(desk.suggestions, cursor(), onTap)
        BasicTextField(
            value = typed,
            onValueChange = { writer.take(here, it, field) },
            textStyle = style.copy(color = Surface.ink),
            onTextLayout = { layout = it },
            cursorBrush = SolidColor(if (active) accent.fill else Color.Transparent),
            visualTransformation = if (typed.text == value.text) transformation else NoteBuffered(value, typed.selection.min, transformation),
            keyboardOptions = when {
                code -> KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false)
                text -> KeyboardOptions(capitalization = KeyboardCapitalization.Sentences)
                else -> KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Next)
            },
            keyboardActions = KeyboardActions(onNext = { writer.typed(RoomNoteFormat.ROOM_NOTE_FORMAT_NEXT_CELL) }),
            modifier = Modifier
                .onGloballyPositioned { placed ->
                    val tap = desk.places.tap
                    val now = layout
                    if (active && tap != null && now != null && now.layoutInput.text.length == shown.length) {
                        desk.places.tap = null
                        val words = writer.page.words(TextRange(tap.lead.coerceAtMost(writer.page.body.length)), here).start
                        val lead = if (code) words else markup.originalToTransformed(words)
                        val top = placed.localToRoot(Offset(0f, now.getLineTop(now.getLineForOffset(lead)))).y
                        desk.scroll.dispatchRawDelta(top - tap.at.top)
                    }
                }
                .then(drawn)
                .then(if (active) Modifier.focusRequester(desk.focus) else Modifier)
                .onFocusChanged { writer.focusChanged(here, kind, field, it.isFocused) }
                .onPreviewKeyEvent { it.key == Key.Backspace && it.type == KeyEventType.KeyDown && writer.backspaces(here, field) }
                .testTag(if (here.part == 0 && text) "${desk.tag}-body" else "${desk.tag}-body-${here.part}")
                .semantics { contentDescription = label },
        )
    }
}

@Composable
private fun NoteAutosaveStrip(
    autosave: RoomAutosave,
    onTap: (String) -> Unit,
) {
    if (autosave.label.isEmpty() && autosave.reload_label.isEmpty()) return
    // The page's header says how the save went; the strip is for a reload.
    if (LocalCanvasFills.current && autosave.reload_label.isEmpty()) return

    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .testTag("note-autosave-strip"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (autosave.label.isNotEmpty()) {
            KitText(
                text = autosave.label,
                rung = KitType.Meta,
                color = if (autosave.notSaved()) StateColor.Red.text else Surface.meta,
                modifier = Modifier.weight(1f),
            )
        } else {
            Spacer(Modifier.weight(1f))
        }
        if (autosave.reload_label.isNotEmpty() && autosave.reload_selector_id.isNotEmpty()) {
            KitLink(
                label = autosave.reload_label,
                onClick = { onTap(autosave.reload_selector_id) },
                dense = true,
                modifier = Modifier.testTag(autosave.reload_selector_id),
            )
        }
    }
}

/** The missing-link bar stands only while the caret is inside that link and no suggestion list is up. */
internal fun noteMissingShown(editor: RoomNoteEditor, caret: Int, mentionOpen: Boolean): Boolean =
    !editor.read_only && !mentionOpen && editor.missing_label.isNotEmpty() &&
        caret >= editor.missing_start && caret <= editor.missing_end && editor.missing_end > editor.missing_start

@Composable
private fun NoteSuggestionAtCaret(
    suggest: RoomNoteMentionSuggest,
    caret: androidx.compose.ui.geometry.Rect?,
    onTap: (String) -> Unit,
) {
    val density = LocalDensity.current
    val bottomInset = maxOf(WindowInsets.ime.getBottom(density), WindowInsets.navigationBars.getBottom(density))
    val root = LocalView.current.rootView
    val barHeight = with(density) { KitGeometry.ROW_MIN.roundToPx() }
    val gap = with(density) { 6.dp.roundToPx() }
    val listHeight = with(density) {
        minOf(SuggestionRowHeight * maxOf(suggest.candidates.size, 1), SuggestionRowHeight * 3 + 24.dp).roundToPx()
    }
    val position = remember(bottomInset, barHeight, root, caret, listHeight) {
        object : PopupPositionProvider {
            override fun calculatePosition(
                anchorBounds: IntRect,
                windowSize: IntSize,
                layoutDirection: LayoutDirection,
                popupContentSize: IntSize,
            ): IntOffset {
                val top = anchorBounds.top + (caret?.top ?: 0f).toInt()
                val bottom = anchorBounds.top + (caret?.bottom ?: 0f).toInt()
                val room = root.height - bottomInset - barHeight
                val height = maxOf(popupContentSize.height, listHeight)
                val y = if (bottom + gap + height <= room) bottom + gap else maxOf(top - gap - height, 0)
                return IntOffset(0, y)
            }
        }
    }
    Popup(popupPositionProvider = position, properties = PopupProperties(focusable = false)) {
        KitSuggestionList(
            suggest = suggest,
            tagPrefix = "note-suggest",
            onTap = onTap,
            modifier = Modifier.padding(horizontal = KitGeometry.GUTTER),
        )
    }
}

/** THE KEYBOARD TOOLBAR every app shares (Notes and Docs' formatting keys, Reminders' add-row keys): one glass capsule of 48 dp icon keys just above the keyboard; the keys scroll sideways and, while the keyboard is up, the key that hides it stays pinned at the end. The screen chooses the actions. */
@Composable
internal fun <T> KeyboardToolbar(
    actions: List<T>,
    hideTag: String = "keyboard-hide",
    modifier: Modifier = Modifier,
    key: @Composable (T) -> Unit,
) {
    val focus = LocalFocusManager.current
    val keyboardUp = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    Column(modifier.fillMaxWidth().padding(8.dp)) {
        Row(
            Modifier.fillMaxWidth().bandGround(RoundedCornerShape(28.dp))
                .heightIn(min = 56.dp).padding(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BoxWithConstraints(Modifier.weight(1f)) {
                val width = maxWidth
                Row(
                    Modifier.horizontalScroll(rememberScrollState()).widthIn(min = width),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    actions.forEach { key(it) }
                }
            }
            if (keyboardUp) KeyboardKey("KeyboardHide", KitWords.NOTE_HIDE_KEYBOARD, hideTag) { focus.clearFocus() }
        }
    }
}

/** One key of the keyboard toolbar: an 18 dp glyph in a 48 dp target, in the accent when `selected` and dimmed when it would do nothing. */
@Composable
internal fun KeyboardKey(
    iconKey: String,
    label: String,
    tag: String,
    selected: Boolean = false,
    enabled: Boolean = true,
    glyph: (@Composable () -> Unit)? = null,
    onPress: () -> Unit,
) {
    Box(
        Modifier
            .size(48.dp)
            .clip(RoundedCornerShape(8.dp))
            .clickable(enabled = enabled, onClick = onPress)
            .testTag(tag)
            .semantics {
                role = Role.Button
                contentDescription = label
                this.selected = selected
            },
        contentAlignment = Alignment.Center,
    ) {
        if (glyph != null) glyph()
        else CentraidIcon(
            iconKey = iconKey,
            tint = if (!enabled) centraidColor("textDisabled") else if (selected) appAccent().fill else Surface.ink,
            size = 18.dp,
        )
    }
}

@Composable
private fun NoteEditorContext(chips: List<RoomChip>) {
    val context = chips.filter { it.selector_id.isEmpty() && it.remove_selector_id.isEmpty() }
    if (context.isNotEmpty()) {
        FlowRow(Modifier.padding(horizontal = KitGeometry.GUTTER), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            context.forEach { org.centraid.android.kit.StatusChipView(it) }
        }
    }
}

@Composable
private fun NoteByline(byline: String, starred: Boolean) {
    if (byline.isEmpty()) return
    val pull = with(androidx.compose.ui.platform.LocalDensity.current) { 6.dp.roundToPx() }
    Row(
        Modifier.fillMaxWidth().testTag("note-byline").layout { measurable, constraints ->
            val placeable = measurable.measure(constraints)
            layout(placeable.width, placeable.height - pull) { placeable.place(0, -pull) }
        },
        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.Start),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (starred) CentraidIcon("Star", tint = appAccent("notes").text, size = with(LocalDensity.current) { 14.sp.toDp() })
        KitText(byline, KitType.Meta, Surface.meta)
    }
}

@Composable
private fun NoteEditorTags(tags: RoomTags?, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    if (tags != null) RoomTagsBlock(tags, onTap, onChange, Modifier.testTag("note-editor-tags"), inset = false)
}

@Composable
private fun NoteEditorDetails(details: List<RoomBlock>, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    CompositionLocalProvider(LocalBlockInSection provides true) {
        details.forEach { RoomBlockView(it, onTap, onChange) }
    }
}

internal class MarkdownHighlightTransformation(
    private val ink: Color,
    private val meta: Color,
    private val chips: NoteChipPaints,
    private val codeBg: Color,
    private val caret: IntRange,
    private val density: Density,
    private val rowFontSize: TextUnit,
    private val rowLineHeight: TextUnit,
    private val widthOf: (String) -> Int,
) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val markup = NoteMarkup(text.text, caret, arrows = true)
        val raw = text.text
        fun lineEnd(from: Int) = raw.indexOf('\n', from).let { if (it < 0) raw.length else it }
        val styled = buildAnnotatedString {
            append(markup.shown)
            fun span(style: SpanStyle, from: Int, until: Int) =
                addStyle(style, markup.originalToTransformed(from), markup.originalToTransformed(until))
            NOTE_HEADING.findAll(raw).forEach { span(SpanStyle(fontWeight = FontWeight.Bold, color = ink), it.range.first, it.range.last + 1) }
            markup.checks.filter { it.checked }.forEach {
                span(SpanStyle(color = meta, textDecoration = TextDecoration.LineThrough), minOf(it.from + 6, lineEnd(it.from)), lineEnd(it.from))
            }
            markSpans(markup, meta, chips, codeBg)
            with(density) {
                val gap = NOTE_CHIP_PAD.toSp()
                markup.chips.forEach { range ->
                    val from = markup.originalToTransformed(range.first)
                    val until = markup.originalToTransformed(range.last + 1)
                    if (from > 0 && markup.shown[from - 1] == ' ') addStyle(SpanStyle(letterSpacing = gap), from - 1, from)
                    if (until < markup.shown.length && markup.shown[until] == ' ') addStyle(SpanStyle(letterSpacing = gap), until, until + 1)
                }
                markup.items.forEach { item ->
                    val drawn = widthOf(if (item.drawn) "•" else item.mark)
                    val space = widthOf(" ")
                    val lead = NOTE_LIST_STEP.toPx() * item.depth
                    addStyle(
                        ParagraphStyle(
                            textIndent = TextIndent(
                                firstLine = (lead - item.indent * space).coerceAtLeast(0f).toSp(),
                                restLine = (lead + drawn + NOTE_LIST_GAP.toPx()).toSp(),
                            ),
                        ),
                        markup.originalToTransformed(item.from), markup.originalToTransformed(lineEnd(item.from)),
                    )
                    val after = item.from + item.indent + item.mark.length
                    span(SpanStyle(color = if (item.drawn) Color.Transparent else meta), item.from, after)
                    span(SpanStyle(letterSpacing = (drawn + NOTE_LIST_GAP.toPx() - widthOf(item.mark) - space).toSp()), after, after + 1)
                }
                val slot = rowFontSize.toPx() * NOTE_CHECK_SLOT.length
                val pitch = maxOf(NOTE_CHECK_PITCH.toPx(), rowLineHeight.toPx() + NOTE_STACK_GAP.toPx())
                markup.checks.forEach { check ->
                    val start = (NOTE_CHECK_TEXT_START + NOTE_LIST_STEP * check.depth).toPx()
                    addStyle(
                        noteCheckParagraphStyle(start.toSp(), (start - slot).toSp(), (pitch - 2f * NOTE_CHECK_SEAM_HEIGHT.toPx()).toSp()),
                        markup.originalToTransformed(check.from - check.indent), markup.originalToTransformed(lineEnd(check.from)),
                    )
                }
                val checkLines = markup.checks.map { it.from - it.indent }.toSet()
                var start = 0
                raw.split("\n").dropLast(1).forEach { line ->
                    val newline = start + line.length
                    val seam = when {
                        start in checkLines -> NOTE_CHECK_SEAM_HEIGHT
                        line.isEmpty() -> if (caret.first == newline && caret.last == newline) null else NOTE_BLANK_SEAM.toSp()
                        else -> NOTE_LINE_SEAM.toSp()
                    }
                    if (seam != null) {
                        val at = markup.originalToTransformed(newline)
                        addStyle(noteSeamStyle(seam), at, at + 1)
                        addStyle(SpanStyle(fontSize = seam), at, at + 1)
                    }
                    start = newline + 1
                }
            }
        }
        return TransformedText(styled, markup)
    }
}

/** A cell is one line of words: only the marks inside it are read. */
private class NoteCellTransformation(private val paint: NotePaint, private val caret: IntRange) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val markup = NoteMarkup(text.text, caret, lines = false, arrows = true)
        return TransformedText(
            buildAnnotatedString {
                append(markup.shown)
                markSpans(markup, paint.meta, paint.chips, paint.codeBg)
            },
            markup,
        )
    }
}

private fun AnnotatedString.Builder.markSpans(markup: NoteMarkup, meta: Color, chips: NoteChipPaints, codeBg: Color) {
    fun place(style: SpanStyle, from: Int, until: Int) =
        addStyle(style, markup.originalToTransformed(from), markup.originalToTransformed(until))
    markup.chips.forEach { range ->
        place(SpanStyle(color = chips.of(markup.raw, range).text, fontWeight = FontWeight.SemiBold), range.first, range.last + 1)
    }
    markup.tokens.forEach { token ->
        val style = when (token.mark) {
            NoteMark.BOLD -> SpanStyle(fontWeight = FontWeight.Bold)
            NoteMark.ITALIC -> SpanStyle(fontStyle = FontStyle.Italic)
            NoteMark.STRIKE -> SpanStyle(color = meta, textDecoration = TextDecoration.LineThrough)
            NoteMark.CODE -> SpanStyle(fontFamily = FontFamily.Monospace, background = codeBg)
            NoteMark.LINK, NoteMark.ADDRESS -> SpanStyle(fontWeight = FontWeight.SemiBold)
            NoteMark.HIGHLIGHT, NoteMark.WIKI -> return@forEach
        }
        place(style, token.from, token.until)
    }
    markup.arrows.forEach { token ->
        val at = markup.originalToTransformed(token.until - token.close)
        addStyle(SpanStyle(letterSpacing = NOTE_LINK_ROOM, fontWeight = FontWeight.Normal), at, at + 1)
    }
}

internal class NoteChipPaint(val text: Color, val fill: Color)

/** What colour a chip in the note's words wears: its kind's, from the rendered spans the core sent, else a mention's. */
internal class NoteChipPaints(private val byTitle: Map<String, NoteChipPaint>, private val fallback: NoteChipPaint) {
    fun of(raw: String, range: IntRange): NoteChipPaint {
        val token = raw.substring(range.first, range.last + 1)
        val title = if (token.startsWith("[[") && token.endsWith("]]")) token.substring(2, token.length - 2) else token
        return byTitle[title] ?: fallback
    }

    override fun equals(other: Any?) = other is NoteChipPaints && other.byTitle === byTitle && other.fallback === fallback
    override fun hashCode() = System.identityHashCode(byTitle) * 31 + System.identityHashCode(fallback)
}

/** The inks the words are written in. */
private data class NotePaint(val ink: Color, val meta: Color, val codeBg: Color, val chips: NoteChipPaints)

@Composable
private fun notePaint(rich: List<RoomRichLine>): NotePaint {
    val mention = appAccent("people")
    val text = mention.text
    val tint = mention.tint ?: mention.wash(centraidDark())
    val chip = remember(text, tint) { NoteChipPaint(text, tint) }
    return NotePaint(Surface.ink, Surface.meta, Surface.fill, noteChipPaints(rich, chip))
}

@Composable
private fun noteChipPaints(rich: List<RoomRichLine>, fallback: NoteChipPaint): NoteChipPaints {
    val dark = centraidDark()
    val red = StateColor.Red
    val meta = Surface.meta
    val fill = Surface.fill
    val redText = red.text
    val redTint = red.tint
    val kinds = rich.flatMap { line -> line.spans + line.table?.rows.orEmpty().flatMap { row -> row.cells.flatMap { it.spans } } }.filter {
        it.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_LINK || it.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MENTION ||
            it.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING || it.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED
    }
    val hues = kinds.associate { it.text to appAccent(it.hue_key) }
    return remember(kinds, hues, dark, redText, redTint, meta, fill, fallback) {
        NoteChipPaints(
            kinds.associate { span ->
                span.text to when {
                    span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING -> NoteChipPaint(redText, redTint)
                    span.kind == RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED -> NoteChipPaint(meta, fill)
                    span.hue_key.isEmpty() -> NoteChipPaint(Color.Unspecified, fill)
                    else -> hues.getValue(span.text).let { accent -> NoteChipPaint(accent.text, accent.tint ?: accent.wash(dark)) }
                }
            }.mapValues { (_, paint) -> if (paint.text == Color.Unspecified) NoteChipPaint(fallback.text, paint.fill) else paint },
            fallback,
        )
    }
}

/** The rounded pill behind each mention and link, drawn from the laid-out text. */
private fun Modifier.notePills(
    markup: NoteMarkup,
    layout: () -> TextLayoutResult?,
    paints: NoteChipPaints,
): Modifier = drawBehind {
    val result = layout() ?: return@drawBehind
    val length = result.layoutInput.text.length
    val padX = NOTE_CHIP_PAD.toPx()
    val padY = 1.dp.toPx()
    val radius = androidx.compose.ui.geometry.CornerRadius(8.dp.toPx())
    markup.chips.forEach { range ->
        val start = markup.originalToTransformed(range.first).coerceIn(0, length)
        val end = markup.originalToTransformed(range.last + 1).coerceIn(0, length)
        if (end <= start) return@forEach
        val fill = paints.of(markup.raw, range).fill
        val tail = noteChipTail(markup.raw.getOrNull(range.last + 1)).toPx()
        for (line in result.getLineForOffset(start)..result.getLineForOffset(end - 1)) {
            val from = maxOf(start, result.getLineStart(line))
            val until = minOf(end, result.getLineEnd(line))
            if (until <= from) continue
            val left = result.getBoundingBox(from).left
            val right = result.getBoundingBox(until - 1).right
            drawRoundRect(
                color = fill,
                topLeft = androidx.compose.ui.geometry.Offset(left - padX, result.getLineTop(line) - padY),
                size = androidx.compose.ui.geometry.Size(right - left + padX + tail, result.getLineBottom(line) - result.getLineTop(line) + padY * 2),
                cornerRadius = radius,
            )
        }
    }
}

internal val NOTE_CHIP_PAD = 4.dp

/** A chip's ground barely shows on a light page, so the full stop after it stands close: the room would read as a gap. */
internal fun noteChipTail(next: Char?): Dp = if (next != null && next in ".,;:!?)") 1.dp else NOTE_CHIP_PAD

internal val NOTE_LIST_GAP = 10.dp
internal val NOTE_LIST_STEP = 20.dp
internal val NOTE_STACK_GAP = 6.dp
internal val NOTE_CHECK_SIZE = 18.dp
internal val NOTE_CHECK_PITCH = 34.dp
internal val NOTE_CHECK_TARGET = 48.dp
internal val NOTE_CHECK_TEXT_START = NOTE_CHECK_SIZE + NOTE_LIST_GAP

internal val NOTE_CHECK_SEAM_HEIGHT = 1.sp
internal val NOTE_LINE_SEAM = 3.dp
internal val NOTE_BLANK_SEAM = 6.dp

internal fun noteSeamStyle(height: TextUnit) = ParagraphStyle(
    lineHeight = height,
    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Bottom, LineHeightStyle.Trim.None),
)

internal fun noteCheckParagraphStyle(rest: TextUnit, first: TextUnit, pitch: TextUnit) = ParagraphStyle(
    lineHeight = pitch,
    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
    textIndent = TextIndent(firstLine = first, restLine = rest),
)

/** The grounds, underlines and arrows of the marks in the words. */
private fun Modifier.noteMarks(markup: NoteMarkup, layout: () -> TextLayoutResult?): Modifier = richMarks(
    layout,
    highlights = markup.tokens.filter { it.mark == NoteMark.HIGHLIGHT }.map { markup.originalToTransformed(it.from) until markup.originalToTransformed(it.until) },
    links = markup.links.map {
        LinkPlace(markup.originalToTransformed(it.from + it.open), markup.originalToTransformed(it.until - it.close), arrow = it in markup.arrows)
    },
)

/** The mark of each bulleted line, drawn over its hyphen where reading draws it. */
private fun Modifier.noteListMarks(markup: NoteMarkup, layout: () -> TextLayoutResult?, ink: Color, width: Int): Modifier {
    val items = markup.items.filter { it.drawn }
    return if (items.isEmpty()) this else drawBehind {
        val result = layout() ?: return@drawBehind
        items.forEach { item ->
            val at = markup.originalToTransformed(item.from + item.indent)
            if (at < result.layoutInput.text.length) {
                val box = result.getBoundingBox(at)
                drawListMark(item.depth, Offset(box.left + width / 2f, box.center.y), ink)
            }
        }
    }
}

/** The round box of each checklist line, drawn over the slot its mark leaves; a tap on it flips the mark. */
private fun Modifier.noteCheckBoxes(
    markup: NoteMarkup,
    layout: () -> TextLayoutResult?,
    ring: Color,
    fill: Color,
    tick: Color,
    onToggle: (NoteCheck) -> Unit,
): Modifier = composed {
    val checkDensity = LocalDensity.current
    val size = with(checkDensity) { NOTE_CHECK_SIZE.toPx() }
    fun boxes(): List<Pair<NoteCheck, androidx.compose.ui.geometry.Rect>> {
        val result = layout() ?: return emptyList()
        return markup.checks.mapNotNull { check ->
            val at = markup.originalToTransformed(check.from)
            if (at >= result.layoutInput.text.length) return@mapNotNull null
            val line = result.getBoundingBox(at)
            check to androidx.compose.ui.geometry.Rect(
                androidx.compose.ui.geometry.Offset(with(checkDensity) { (NOTE_LIST_STEP * check.depth).toPx() }, line.center.y - size / 2f),
                androidx.compose.ui.geometry.Size(size, size),
            )
        }
    }
    this
        .drawWithContent {
            drawContent()
            boxes().forEach { (check, box) ->
                val center = box.center
                if (check.checked) {
                    drawCircle(fill, size / 2f, center)
                    val tickPath = androidx.compose.ui.graphics.Path().apply {
                        moveTo(center.x - size * 0.22f, center.y)
                        lineTo(center.x - size * 0.06f, center.y + size * 0.16f)
                        lineTo(center.x + size * 0.24f, center.y - size * 0.16f)
                    }
                    drawPath(tickPath, tick, style = androidx.compose.ui.graphics.drawscope.Stroke(width = 2f * density, cap = androidx.compose.ui.graphics.StrokeCap.Round))
                } else {
                    drawCircle(ring, size / 2f - 0.8f * density, center, style = androidx.compose.ui.graphics.drawscope.Stroke(width = 1.6f * density))
                }
            }
        }
        .pointerInput(markup, checkDensity) {
            awaitEachGesture {
                val down = awaitFirstDown(pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial)
                val hit = boxes().minByOrNull { (_, box) -> kotlin.math.abs(box.center.y - down.position.y) }
                    ?.takeIf { (_, box) ->
                        down.position.x < box.left + NOTE_CHECK_TEXT_START.toPx() &&
                            kotlin.math.abs(box.center.y - down.position.y) <= NOTE_CHECK_TARGET.toPx() / 2f
                    }
                    ?.first
                if (hit != null) {
                    down.consume()
                    val up = waitForUpOrCancellation(pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial)
                    if (up != null) {
                        up.consume()
                        onToggle(hit)
                    }
                }
            }
        }
}
