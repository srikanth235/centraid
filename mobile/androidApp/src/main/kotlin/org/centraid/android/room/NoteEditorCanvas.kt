package org.centraid.android.room

import org.centraid.android.kit.KitMenu
import org.centraid.android.kit.KitMenuCheck
import org.centraid.android.kit.KitMenuItem
import org.centraid.android.kit.IconKey
import org.centraid.android.kit.bandGround
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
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
import centraid.core.v1.RoomNoteEdited
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import centraid.core.v1.RoomNoteTriggered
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

internal class NoteEditorState(editor: RoomNoteEditor) {
    private var lastSentSeq = editor.accepted_seq
    private var rev = editor.rev
    private var title = editor.title
    private var body = editor.body

    fun onEdit(nextTitle: String, nextBody: TextFieldValue): RoomNoteEdited? {
        if (nextTitle == title && nextBody.text == body) return null
        title = nextTitle
        body = nextBody.text
        lastSentSeq += 1L
        return RoomNoteEdited(
            title = title,
            body = body,
            seq = lastSentSeq,
            rev = rev,
            caret = nextBody.selection.min,
        )
    }

    /**
     * Whether the page now shows the core's words: never an answer to an earlier edit, and never a change
     * from outside while the member is writing.
     */
    fun takes(editor: RoomNoteEditor, writing: Boolean): Boolean {
        if (editor.accepted_seq < lastSentSeq || (writing && editor.rev != rev)) return false
        if (editor.rev == rev && editor.title == title && editor.body == body) return false
        lastSentSeq = editor.accepted_seq
        rev = editor.rev
        title = editor.title
        body = editor.body
        return true
    }
}

internal data class DetectedNoteTrigger(
    val trigger: String,
    val query: String,
)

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
    val controller = remember(selectorId) { NoteEditorState(editor) }
    var titleValue by remember(selectorId) {
        mutableStateOf(TextFieldValue(text = editor.title, selection = TextRange(editor.title.length)))
    }
    var bodyValue by remember(selectorId) {
        mutableStateOf(TextFieldValue(text = editor.body, selection = TextRange((editor.caret ?: editor.body.length).coerceIn(0, editor.body.length))))
    }
    var bodyEditing by remember(selectorId) { mutableStateOf(editor.focused || bodyOnly || editor.body.isEmpty()) }
    var bodyHadFocus by remember(selectorId) { mutableStateOf(false) }
    var titleFocused by remember(selectorId) { mutableStateOf(false) }
    val focusManager = LocalFocusManager.current
    var lastTrigger by remember(selectorId) { mutableStateOf<DetectedNoteTrigger?>(null) }


    val bodyFocus = remember(selectorId) { FocusRequester() }
    var bodyAsked by remember(selectorId) { mutableStateOf(0) }
    val places = remember(selectorId) { ProsePlaces() }
    val scroll = rememberScrollState()
    val caretReveal = remember(selectorId) { BringIntoViewRequester() }
    var bodyLayout by remember(selectorId) { mutableStateOf<TextLayoutResult?>(null) }
    // A reply can still describe the old caret when the member resumes writing elsewhere.
    val activeSuggestions = editor.suggest?.takeIf {
        bodyHadFocus && !editor.read_only && it.trigger == lastTrigger?.trigger &&
            it.query == lastTrigger?.query && suggestionListOpen(it)
    }
    val caretRange = bodyValue.selection.min..bodyValue.selection.max
    val bodyMarkup = remember(bodyValue.text, caretRange) { NoteMarkup(bodyValue.text, caretRange) }
    val shownCaret = bodyMarkup.originalToTransformed(bodyValue.selection.min)
    LaunchedEffect(selectorId, bodyLayout, shownCaret, activeSuggestions != null) {
        val layout = bodyLayout ?: return@LaunchedEffect
        val caret = layout.getCursorRect(shownCaret.coerceIn(0, layout.layoutInput.text.length))
        caretReveal.bringIntoView(caret.inflate(24f))
    }
    LaunchedEffect(selectorId, editor.focused) {
        if (editor.focused && !editor.read_only) {
            bodyEditing = true
        }
    }
    LaunchedEffect(selectorId, bodyEditing, bodyAsked) {
        if (bodyEditing && !editor.read_only) {
            androidx.compose.runtime.withFrameNanos { }
            runCatching { bodyFocus.requestFocus() }
        }
    }

    fun emitEdit() {
        val edit = controller.onEdit(titleValue.text, bodyValue) ?: return
        onCanvas(RoomCanvasEvent(selector_id = selectorId, note_edit = edit))
    }

    fun checkTrigger(value: TextFieldValue, afterEdit: Boolean) {
        val detected = detectNoteTrigger(value.text, value.selection.min)
        // An edit closes the core's sheet, so an open trigger is sent again after every edit.
        if (detected != lastTrigger || (afterEdit && detected != null)) {
            lastTrigger = detected
            onCanvas(
                RoomCanvasEvent(
                    selector_id = selectorId,
                    note_trigger = RoomNoteTriggered(
                        trigger = detected?.trigger.orEmpty(),
                        query = detected?.query.orEmpty(),
                    ),
                ),
            )
        }
    }

    fun write(at: Int) {
        bodyValue = bodyValue.copy(selection = TextRange(at))
        checkTrigger(bodyValue, afterEdit = false)
        bodyEditing = true
        bodyAsked++
    }

    fun writeAt(point: Offset?) {
        val tap = point?.let { places.hit(it, editor.rich, bodyValue.text) }
        places.tap = tap
        write(tap?.offset ?: bodyValue.text.length)
    }

    val writing = titleFocused || bodyHadFocus
    LaunchedEffect(editor, writing) {
        if (controller.takes(editor, writing)) {
            if (titleValue.text != editor.title) {
                titleValue = TextFieldValue(
                    text = editor.title,
                    selection = TextRange(titleValue.selection.start.coerceAtMost(editor.title.length)),
                )
            }
            if (bodyValue.text != editor.body) {
                val adopted = TextFieldValue(
                    text = editor.body,
                    selection = TextRange(caretAfterRemoteBody(bodyValue.text, editor.body)),
                )
                bodyValue = adopted
                if (!editor.read_only) checkTrigger(adopted, afterEdit = false)
            }
        }
    }

    val accent = appAccent()
    val inkColor = Surface.ink
    val metaColor = Surface.meta
    val mention = appAccent("people")
    val accentText = mention.text
    val accentTint = mention.tint ?: mention.wash(centraidDark())
    val surfaceFill = Surface.fill

    val defaultChip = remember(accentText, accentTint) { NoteChipPaint(accentText, accentTint) }
    val chipPaints = noteChipPaints(editor.rich, defaultChip)
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer()
    val rowStyle = kitTextStyle(KitType.Row)
    val markdownTransformation = remember(inkColor, metaColor, chipPaints, surfaceFill, caretRange, density, rowStyle, measurer) {
        MarkdownHighlightTransformation(
            density = density,
            rowFontSize = rowStyle.fontSize,
            rowLineHeight = rowStyle.lineHeight,
            widthOf = { measurer.measure(it, rowStyle).size.width },
            ink = inkColor,
            meta = metaColor,
            chips = chipPaints,
            codeBg = surfaceFill,
            caret = caretRange,
        )
    }
    val checkRing = Surface.stroke
    val checkFill = accent.fill
    val checkTick = centraidColor("onAccent")

    Column(
        modifier
            .fillMaxWidth()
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
                        if (places.point(places.page, point)?.let(places::isBelow) == true) write(bodyValue.text.length)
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
                    if (editor.rich.isNotEmpty()) RoomRichText(editor.rich, onTap)
                    else KitText(editor.body, KitType.Row, Surface.ink)
                } else {
                    if (!bodyOnly) {
                        Box(Modifier.fillMaxWidth()) {
                            if (titleValue.text.isEmpty()) {
                                KitText(KitWords.NOTE_EDITOR_TITLE, KitType.Hero, Surface.meta)
                            }
                            BasicTextField(
                                value = titleValue,
                                onValueChange = { incoming ->
                                    titleValue = noteTitle(incoming)
                                    emitEdit()
                                },
                                singleLine = true,
                                textStyle = kitTextStyle(KitType.Hero).copy(color = Surface.ink),
                                cursorBrush = SolidColor(accent.fill),
                                keyboardOptions = KeyboardOptions(
                                    capitalization = KeyboardCapitalization.Sentences,
                                    imeAction = ImeAction.Next,
                                ),
                                keyboardActions = KeyboardActions(onNext = { write(0) }),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .onFocusChanged { titleFocused = it.isFocused }
                                    .testTag("$selectorId-title")
                                    .semantics { contentDescription = KitWords.NOTE_EDITOR_TITLE },
                            )
                        }
                    }

                    NoteByline(editor.byline, editor.starred)
                    NoteEditorTags(editor.tags, onTap, onChange)
                    NoteEditorDetails(editor.details, onTap, onChange)
                    if (!bodyEditing && bodyValue.text.isNotEmpty() && editor.rich.isNotEmpty() && bodyValue.text == editor.body) {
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
                            RoomRichText(editor.rich, onTap, places = places)
                        }
                    } else {
                        val paper = if (bodyOnly) {
                            Modifier.kitCard().padding(horizontal = KitGeometry.CARD_INSET, vertical = 16.dp)
                        } else {
                            Modifier
                        }
                        Box(Modifier.fillMaxWidth().then(paper).heightIn(min = 140.dp).bringIntoViewRequester(caretReveal)) {
                            if (bodyValue.text.isEmpty()) {
                                KitText(KitWords.NOTE_EDITOR_BODY_HINT, KitType.Row, Surface.meta)
                            }
                            if (activeSuggestions != null) {
                                val cursor = bodyLayout?.let { layout ->
                                    layout.getCursorRect(shownCaret.coerceIn(0, layout.layoutInput.text.length))
                                }
                                NoteSuggestionAtCaret(activeSuggestions, cursor, onTap)
                            }
                            BasicTextField(
                                value = bodyValue,
                                onValueChange = { incoming ->
                                    val next = if (bodyOnly) incoming else continueNoteList(bodyValue, incoming)
                                    val edited = next.text != bodyValue.text
                                    bodyValue = next
                                    emitEdit()
                                    if (next.composition == null) {
                                        checkTrigger(next, afterEdit = edited)
                                    }
                                },
                                textStyle = kitTextStyle(KitType.Row).copy(color = Surface.ink),
                                onTextLayout = { bodyLayout = it },
                                cursorBrush = SolidColor(accent.fill),
                                visualTransformation = markdownTransformation,
                                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .onGloballyPositioned { field ->
                                        places.prose = field
                                        val tap = places.tap
                                        val layout = bodyLayout
                                        if (tap != null && layout != null && layout.layoutInput.text.length == bodyMarkup.shown.length) {
                                            places.tap = null
                                            val lead = bodyMarkup.originalToTransformed(tap.lead.coerceAtMost(bodyValue.text.length))
                                            val top = field.localToRoot(Offset(0f, layout.getLineTop(layout.getLineForOffset(lead)))).y
                                            scroll.dispatchRawDelta(top - tap.top)
                                        }
                                    }
                                    .notePills(
                                        markup = bodyMarkup,
                                        layout = { bodyLayout },
                                        paints = chipPaints,
                                    )
                                    .noteCheckBoxes(
                                        markup = bodyMarkup,
                                        layout = { bodyLayout },
                                        ring = checkRing,
                                        fill = checkFill,
                                        tick = checkTick,
                                        onToggle = { check ->
                                            val flipped = StringBuilder(bodyValue.text)
                                            flipped.setCharAt(check.from + 3, if (check.checked) ' ' else 'x')
                                            bodyValue = bodyValue.copy(text = flipped.toString())
                                            emitEdit()
                                        },
                                    )
                                    .focusRequester(bodyFocus)
                                    .onFocusChanged {
                                        if (it.isFocused) bodyHadFocus = true
                                        else if (bodyHadFocus) {
                                            bodyHadFocus = false
                                            bodyEditing = false
                                        }
                                    }
                                    .testTag("$selectorId-body")
                                    .semantics {
                                        contentDescription = if (editor.body_only) KitWords.DOC_EDITOR_BODY else KitWords.NOTE_EDITOR_BODY
                                    },
                            )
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

        if (noteMissingShown(editor, bodyValue.selection.min, activeSuggestions != null)) {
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
            NoteFormattingBar(
                selectorId = selectorId,
                modifier = Modifier.onSizeChanged { toolbarHeight.intValue = it.height },
                actions = editor.toolbar,
                current = bodyValue,
                onAction = { action ->
                    val next = applyMarkdownAction(bodyValue, action)
                    val edited = next.text != bodyValue.text
                    bodyValue = next
                    bodyEditing = true
                    emitEdit()
                    checkTrigger(next, afterEdit = edited)
                },
            )
        }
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

/** The formatting keys; one with a [menuIcon] stands in the "Aa" menu, in this order. */
internal enum class MarkdownFormatAction(val key: String, val label: String, val menuIcon: String = "") {
    HEADING("heading", KitWords.NOTE_FORMAT_HEADING, "Heading"),
    BOLD("bold", KitWords.NOTE_FORMAT_BOLD, "Bold"),
    ITALIC("italic", KitWords.NOTE_FORMAT_ITALIC, "Italic"),
    BULLET("bullet", KitWords.NOTE_FORMAT_BULLET_LIST, "ListDots"),
    NUMBER("number", KitWords.NOTE_FORMAT_NUMBER_LIST, "ListNumbers"),
    WIKI_LINK("wiki", KitWords.NOTE_FORMAT_LINK, "Link"),
    CHECKLIST("checklist", KitWords.NOTE_FORMAT_CHECKLIST),
    MENTION("mention", KitWords.NOTE_FORMAT_MENTION),
    TAG("tag", KitWords.NOTE_ADD_TAG),
}

@Composable
private fun NoteFormattingBar(
    selectorId: String,
    actions: List<RoomAction>,
    current: TextFieldValue,
    modifier: Modifier,
    onAction: (MarkdownFormatAction) -> Unit,
) {
    var styles by remember { mutableStateOf(false) }
    KeyboardToolbar(actions, "$selectorId-fmt-hide", modifier.testTag("$selectorId-toolbar")) { action ->
        val kind = action.selector_id.substringAfterLast('/')
        if (kind == "style") {
            Box {
                KeyboardKey(
                    action.icon,
                    action.label,
                    "$selectorId-fmt-style",
                    glyph = { KitText("Aa", KitType.Key, Surface.ink, maxLines = 1) },
                ) { styles = true }
                KitMenu(expanded = styles, onDismissRequest = { styles = false }) {
                    val on = markdownStyles(current)
                    MarkdownFormatAction.entries.filter { it.menuIcon.isNotEmpty() }.forEach { item ->
                        KitMenuItem(
                            text = { KitText(item.label, KitType.Row, Surface.ink) },
                            leadingIcon = { CentraidIcon(item.menuIcon, tint = Surface.ink, size = 20.dp) },
                            trailingIcon = { KitMenuCheck(item in on) },
                            onClick = {
                                styles = false
                                onAction(item)
                            },
                            modifier = Modifier.testTag("$selectorId-fmt-${item.key}").semantics { selected = item in on },
                        )
                    }
                }
            }
        } else {
            MarkdownFormatAction.entries.firstOrNull { it.key == kind }?.let { format ->
                KeyboardKey(action.icon, action.label, "$selectorId-fmt-$kind") { onAction(format) }
            }
        }
    }
}

/** THE KEYBOARD TOOLBAR every app shares (Notes and Docs' formatting keys, Reminders' add-row keys): one glass capsule of 48 dp icon keys just above the keyboard; the keys scroll sideways and, while the keyboard is up, the key that hides it stays pinned at the end. The screen chooses the actions. */
@Composable
internal fun KeyboardToolbar(
    actions: List<RoomAction>,
    hideTag: String = "keyboard-hide",
    modifier: Modifier = Modifier,
    key: @Composable (RoomAction) -> Unit,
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

/** One key of the keyboard toolbar: an 18 dp glyph in a 48 dp target, in the accent when `selected`. */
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
        else CentraidIcon(iconKey = iconKey, tint = if (selected) appAccent().fill else Surface.ink, size = 18.dp)
    }
}

private val LINE_MARK = Regex("^( *)(#{1,3} |[-*+] \\[[ xX]](?: |$)|[-*+] |[0-9]{1,9}\\. )?")

private fun lineMark(text: String, start: Int, end: Int): Pair<MarkdownFormatAction?, IntRange> {
    val found = LINE_MARK.find(text.substring(start, end))
    val mark = found?.groupValues?.get(2).orEmpty()
    val from = start + (found?.groupValues?.get(1)?.length ?: 0)
    val action = when {
        mark.isEmpty() -> null
        mark.startsWith("#") -> MarkdownFormatAction.HEADING
        "[" in mark -> MarkdownFormatAction.CHECKLIST
        mark[0].isDigit() -> MarkdownFormatAction.NUMBER
        else -> MarkdownFormatAction.BULLET
    }
    return action to (from until from + mark.length)
}

/** Apply a single Return before the next keystroke can outrun the core's list continuation. */
internal fun continueNoteList(before: TextFieldValue, typed: TextFieldValue): TextFieldValue {
    val text = before.text
    val caret = typed.selection.start
    val at = caret - 1
    if (typed.composition != null || !typed.selection.collapsed || !before.selection.collapsed ||
        typed.text.length != text.length + 1 || typed.text.getOrNull(at) != '\n' ||
        !typed.text.regionMatches(0, text, 0, at) || !typed.text.regionMatches(caret, text, at, text.length - at)
    ) return typed

    val start = text.lastIndexOf('\n', at - 1) + 1
    val (kind, range) = lineMark(text, start, at)
    val next = when (kind) {
        MarkdownFormatAction.CHECKLIST -> text.substring(range).take(2) + "[ ] "
        MarkdownFormatAction.BULLET -> text.substring(range)
        MarkdownFormatAction.NUMBER -> (text.substring(range).dropLast(2).toInt() + 1).toString() + ". "
        else -> return typed
    }
    val end = text.indexOf('\n', at).let { if (it < 0) text.length else it }
    if (text.substring(range.last + 1, end).isBlank()) {
        return TextFieldValue(text.removeRange(start, at), TextRange(start))
    }
    val prefix = text.substring(start, range.first) + next
    return TextFieldValue(typed.text.replaceRange(caret, caret, prefix), TextRange(caret + prefix.length))
}

private fun selectedMarks(text: String, start: Int, end: Int): List<Pair<MarkdownFormatAction?, IntRange>> = buildList {
    var line = text.lastIndexOf('\n', start - 1) + 1
    do {
        val newline = text.indexOf('\n', line)
        add(lineMark(text, line, if (newline < 0) text.length else newline))
        line = newline + 1
    } while (line in 1 until end)
}

private fun MarkdownFormatAction.token(): Regex? = when (this) {
    MarkdownFormatAction.BOLD -> NOTE_BOLD
    MarkdownFormatAction.ITALIC -> NOTE_ITALIC
    MarkdownFormatAction.WIKI_LINK -> NOTE_WIKI
    else -> null
}

private fun MarkdownFormatAction.tokenAround(text: String, start: Int, end: Int): IntRange? =
    token()?.findAll(text)?.map { it.range }?.firstOrNull { it.first <= start && end <= it.last + 1 }

/** The styles the caret or the whole selection stands in. */
internal fun markdownStyles(current: TextFieldValue): Set<MarkdownFormatAction> {
    val start = current.selection.min
    val end = current.selection.max
    val line = selectedMarks(current.text, start, end).map { it.first }.distinct().singleOrNull()
    return setOfNotNull(line) + MarkdownFormatAction.entries.filter { it.tokenAround(current.text, start, end) != null }
}

internal fun applyMarkdownAction(current: TextFieldValue, action: MarkdownFormatAction): TextFieldValue {
    val text = current.text
    val start = current.selection.min
    val end = current.selection.max

    fun wrap(open: String, placeholder: String, close: String = open): TextFieldValue {
        action.tokenAround(text, start, end)?.let { token ->
            val inner = text.substring(token.first + open.length, token.last + 1 - close.length)
            fun moved(at: Int) =
                if (at <= token.first) at else (at - open.length).coerceIn(token.first, token.first + inner.length)
            return TextFieldValue(text.replaceRange(token, inner), TextRange(moved(start), moved(end)))
        }
        val inner = if (start == end) placeholder else text.substring(start, end)
        val space = if (start == end && text.getOrNull(start)?.isWhitespace() == false) " " else ""
        val updated = text.replaceRange(start, end, open + inner + close + space)
        val first = start + open.length
        return TextFieldValue(updated, TextRange(first, first + inner.length))
    }

    // One mark on every line of the selection in place of the one each had, or none when every line has it.
    fun markLines(mark: (Int) -> String): TextFieldValue {
        val marks = selectedMarks(text, start, end)
        val off = action != MarkdownFormatAction.CHECKLIST && marks.all { it.first == action }
        val firstLine = text.lastIndexOf('\n', start - 1) + 1
        var number = 0
        if (action == MarkdownFormatAction.NUMBER && firstLine > 0) {
            val (kind, range) = lineMark(text, text.lastIndexOf('\n', firstLine - 2) + 1, firstLine - 1)
            if (kind == action) number = text.substring(range).dropLast(2).toIntOrNull() ?: 0
        }
        var updated = text
        var from = start
        var until = end
        var grown = 0
        marks.forEach { (kind, range) ->
            number += 1
            if (!off && kind == action && action != MarkdownFormatAction.NUMBER) return@forEach
            val next = if (off) "" else mark(number)
            val width = range.last + 1 - range.first
            updated = updated.replaceRange(range.first + grown, range.first + grown + width, next)
            fun moved(at: Int, original: Int) = when {
                original > range.last -> at + next.length - width
                original > range.first -> range.first + grown + next.length
                else -> at
            }
            from = moved(from, start)
            until = moved(until, end)
            grown += next.length - width
        }
        return TextFieldValue(updated, TextRange(from, until))
    }

    return when (action) {
        MarkdownFormatAction.HEADING -> markLines { "# " }
        MarkdownFormatAction.CHECKLIST -> markLines { "- [ ] " }
        MarkdownFormatAction.BULLET -> markLines { "- " }
        MarkdownFormatAction.NUMBER -> markLines { "$it. " }
        MarkdownFormatAction.BOLD -> wrap("**", "text")
        MarkdownFormatAction.ITALIC -> wrap("*", "text")
        MarkdownFormatAction.WIKI_LINK -> wrap("[[", "link", "]]")
        MarkdownFormatAction.MENTION, MarkdownFormatAction.TAG -> {
            val mark = if (action == MarkdownFormatAction.TAG) "#" else "@"
            val inserted = if (text.getOrNull(start - 1)?.isWhitespace() == false) " $mark" else mark
            TextFieldValue(text.replaceRange(start, start, inserted), TextRange(start + inserted.length))
        }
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
        val markup = NoteMarkup(text.text, caret)
        val raw = text.text
        fun AnnotatedString.Builder.span(style: SpanStyle, from: Int, until: Int) =
            addStyle(style, markup.originalToTransformed(from), markup.originalToTransformed(until))
        val styled = buildAnnotatedString {
            append(markup.shown)
            var lineStart = 0
            raw.split("\n").forEach { line ->
                val lineEnd = lineStart + line.length
                if (NOTE_HEADING.matchesAt(line, 0)) {
                    span(SpanStyle(fontWeight = FontWeight.Bold, color = ink), lineStart, lineEnd)
                } else if (line.startsWith("- [x] ") || line.startsWith("- [X] ")) {
                    span(SpanStyle(color = meta, textDecoration = TextDecoration.LineThrough), lineStart + 6, lineEnd)
                }
                lineStart = lineEnd + 1
            }
            applyMarkdownSpans(raw, chips, codeBg) { style, from, until -> span(style, from, until) }
            with(density) {
                val gap = NOTE_CHIP_PAD.toSp()
                noteMentionSpans(raw).forEach { range ->
                    val from = markup.originalToTransformed(range.first)
                    val until = markup.originalToTransformed(range.last + 1)
                    if (from > 0 && markup.shown[from - 1] == ' ') addStyle(SpanStyle(letterSpacing = gap), from - 1, from)
                    if (until < markup.shown.length && markup.shown[until] == ' ') addStyle(SpanStyle(letterSpacing = gap), until, until + 1)
                }
                NOTE_LIST_MARK.findAll(raw).forEach { item ->
                    val (indent, mark) = item.destructured
                    val from = item.range.first
                    val newline = raw.indexOf('\n', from)
                    val drawn = widthOf(if (mark == "-" || mark == "*") "•" else mark)
                    val space = widthOf(" ")
                    val lead = NOTE_LIST_STEP.toPx() * (indent.length / 2)
                    addStyle(
                        ParagraphStyle(
                            textIndent = TextIndent(
                                firstLine = (lead - indent.length * space).coerceAtLeast(0f).toSp(),
                                restLine = (lead + drawn + NOTE_LIST_GAP.toPx()).toSp(),
                            ),
                        ),
                        markup.originalToTransformed(from), markup.originalToTransformed(if (newline < 0) raw.length else newline),
                    )
                    val after = from + indent.length + mark.length
                    span(SpanStyle(color = meta), from, after)
                    span(SpanStyle(letterSpacing = (drawn + NOTE_LIST_GAP.toPx() - widthOf(mark) - space).toSp()), after, after + 1)
                }
                val start = NOTE_CHECK_TEXT_START.toSp()
                val pitch = maxOf(NOTE_CHECK_PITCH.toPx(), rowLineHeight.toPx() + NOTE_STACK_GAP.toPx())
                val paragraph = noteCheckParagraphStyle(
                    start,
                    (start.toPx() - rowFontSize.toPx() * NOTE_CHECK_SLOT.length).toSp(),
                    (pitch - 2f * NOTE_CHECK_SEAM_HEIGHT.toPx()).toSp(),
                )
                markup.checks.forEach { check ->
                    val newline = raw.indexOf('\n', check.from)
                    val lineEnd = if (newline < 0) raw.length else newline
                    addStyle(paragraph, markup.originalToTransformed(check.from), markup.originalToTransformed(lineEnd))
                }
                val checkStarts = markup.checks.map { it.from }.toSet()
                var start0 = 0
                raw.split("\n").dropLast(1).forEach { line ->
                    val newline = start0 + line.length
                    val seam = when {
                        start0 in checkStarts -> NOTE_CHECK_SEAM_HEIGHT
                        line.isEmpty() -> if (caret.first == newline && caret.last == newline) null else NOTE_BLANK_SEAM.toSp()
                        else -> NOTE_LINE_SEAM.toSp()
                    }
                    if (seam != null) {
                        val at = markup.originalToTransformed(newline)
                        addStyle(noteSeamStyle(seam), at, at + 1)
                        addStyle(SpanStyle(fontSize = seam), at, at + 1)
                    }
                    start0 = newline + 1
                }
            }
        }
        return TransformedText(styled, markup)
    }
}

private fun AnnotatedString.Builder.applyMarkdownSpans(
    raw: String,
    chips: NoteChipPaints,
    codeBg: Color,
    place: (SpanStyle, Int, Int) -> Unit = { style, from, until -> addStyle(style, from, until) },
) {
    noteMentionSpans(raw).forEach { range ->
        place(SpanStyle(color = chips.of(raw, range).text, fontWeight = FontWeight.SemiBold), range.first, range.last + 1)
    }
    NOTE_BOLD.findAll(raw).forEach { match ->
        place(SpanStyle(fontWeight = FontWeight.Bold), match.range.first, match.range.last + 1)
    }
    NOTE_ITALIC.findAll(raw).forEach { match ->
        place(SpanStyle(fontStyle = FontStyle.Italic), match.range.first, match.range.last + 1)
    }
    NOTE_CODE.findAll(raw).forEach { match ->
        place(SpanStyle(fontFamily = FontFamily.Monospace, background = codeBg), match.range.first, match.range.last + 1)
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

@Composable
private fun noteChipPaints(rich: List<RoomRichLine>, fallback: NoteChipPaint): NoteChipPaints {
    val dark = centraidDark()
    val red = StateColor.Red
    val meta = Surface.meta
    val fill = Surface.fill
    val redText = red.text
    val redTint = red.tint
    val kinds = rich.flatMap { it.spans }.filter {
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
    noteMentionSpans(markup.raw).forEach { range ->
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
                androidx.compose.ui.geometry.Offset(0f, line.center.y - size / 2f),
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
                val hit = if (down.position.x < NOTE_CHECK_TEXT_START.toPx()) {
                    boxes().minByOrNull { (_, box) -> kotlin.math.abs(box.center.y - down.position.y) }
                        ?.takeIf { (_, box) -> kotlin.math.abs(box.center.y - down.position.y) <= NOTE_CHECK_TARGET.toPx() / 2f }
                        ?.first
                } else null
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
