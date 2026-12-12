package dev.centraid.android.room

import dev.centraid.android.kit.KitMenu
import dev.centraid.android.kit.KitMenuItem
import dev.centraid.android.kit.IconKey
import dev.centraid.android.kit.bandGround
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
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import dev.centraid.android.theme.centraidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAutosave
import centraid.core.v1.RoomAutosavePhase
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomNoteEdited
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import centraid.core.v1.RoomNoteTriggered
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitLink
import dev.centraid.android.kit.KitPillButton
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.KitWords
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.theme.centraidDark
import dev.centraid.android.kit.kitTextStyle
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.ui.platform.LocalView

internal class NoteEditorState(
    initialTitle: String,
    initialBody: String,
    initialRev: Long = 0L,
) {
    var title: String = initialTitle
        private set

    var body: String = initialBody
        private set

    var seq: Long = initialRev
        private set

    private var lastSentSeq: Long = initialRev

    fun onEdit(nextTitle: String, nextBody: String): Triple<String, String, Long>? {
        if (nextTitle == title && nextBody == body) return null
        title = nextTitle
        body = nextBody
        seq += 1L
        lastSentSeq = seq
        return Triple(title, body, seq)
    }

    // Adopt Rust's document only when it differs and no local edit above Rust's rev is unsent.
    fun onRustUpdate(remoteTitle: String, remoteBody: String, rev: Long): Boolean {
        if (rev < lastSentSeq) return false
        if (rev > seq) seq = rev
        if (remoteTitle == title && remoteBody == body) return false
        title = remoteTitle
        body = remoteBody
        lastSentSeq = rev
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
        if (!after.contains("]]")) {
            return DetectedNoteTrigger(trigger = "[[", query = after)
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
        if (!after.contains(' ')) {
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
    val remoteTitle = if (bodyOnly) "" else editor.title
    val controller = remember(selectorId) { NoteEditorState(remoteTitle, editor.body, editor.rev) }
    var titleValue by remember(selectorId) {
        mutableStateOf(TextFieldValue(text = remoteTitle, selection = TextRange(remoteTitle.length)))
    }
    var bodyValue by remember(selectorId) {
        mutableStateOf(TextFieldValue(text = editor.body, selection = TextRange(editor.body.length)))
    }
    var bodyEditing by remember(selectorId) { mutableStateOf(editor.focused || bodyOnly || editor.body.isEmpty()) }
    var bodyHadFocus by remember(selectorId) { mutableStateOf(false) }
    var lastTrigger by remember(selectorId) { mutableStateOf<DetectedNoteTrigger?>(null) }


    val bodyFocus = remember(selectorId) { FocusRequester() }
    val caretReveal = remember(selectorId) { BringIntoViewRequester() }
    var bodyLayout by remember(selectorId) { mutableStateOf<TextLayoutResult?>(null) }
    val mentionListOpen = !editor.read_only && (editor.suggest?.let { it.candidates.isNotEmpty() || it.unavailable.isNotEmpty() } == true)
    LaunchedEffect(selectorId, bodyValue.selection, bodyValue.text, mentionListOpen) {
        val layout = bodyLayout ?: return@LaunchedEffect
        val end = bodyValue.selection.end.coerceIn(0, layout.layoutInput.text.length)
        val caret = layout.getCursorRect(end)
        caretReveal.bringIntoView(caret.inflate(24f))
    }
    LaunchedEffect(selectorId, editor.focused) {
        if (editor.focused && !editor.read_only) {
            bodyEditing = true
        }
    }
    LaunchedEffect(selectorId, bodyEditing) {
        if (bodyEditing && !editor.read_only) {
            androidx.compose.runtime.withFrameNanos { }
            runCatching { bodyFocus.requestFocus() }
        }
    }

    fun emitEdit(nextTitle: String, nextBody: String) {
        controller.onEdit(if (bodyOnly) "" else nextTitle, nextBody)?.let { (t, b, seq) ->
            onCanvas(
                RoomCanvasEvent(
                    selector_id = selectorId,
                    note_edit = RoomNoteEdited(
                        title = t,
                        body = b,
                        seq = seq,
                        base_revision_id = editor.base_revision_id,
                        caret = bodyValue.selection.start,
                    ),
                ),
            )
        }
    }

    fun checkTrigger(value: TextFieldValue, afterEdit: Boolean) {
        val detected = detectNoteTrigger(value.text, value.selection.end)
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

    LaunchedEffect(remoteTitle, editor.body, editor.rev) {
        if (controller.onRustUpdate(remoteTitle, editor.body, editor.rev)) {
            if (titleValue.text != remoteTitle) {
                titleValue = TextFieldValue(
                    text = remoteTitle,
                    selection = TextRange(titleValue.selection.start.coerceAtMost(remoteTitle.length)),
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

    val notesAccent = appAccent("notes")
    val inkColor = Surface.ink
    val metaColor = Surface.meta
    val mention = appAccent("people")
    val accentText = mention.text
    val accentTint = mention.tint ?: mention.wash(centraidDark())
    val surfaceFill = Surface.fill

    val caretRange = bodyValue.selection.min..bodyValue.selection.max
    val markdownTransformation = remember(inkColor, metaColor, accentText, accentTint, surfaceFill, caretRange) {
        MarkdownHighlightTransformation(
            ink = inkColor,
            meta = metaColor,
            accentText = accentText,
            accentTint = accentTint,
            codeBg = surfaceFill,
            caret = caretRange,
        )
    }
    val bodyMarkup = remember(bodyValue.text, caretRange) { NoteMarkup(bodyValue.text, caretRange) }
    val checkRing = centraidColor("lineStrong")
    val checkFill = notesAccent.fill
    val checkTick = centraidColor("onAccent")

    Column(
        modifier
            .fillMaxWidth()
            .testTag(selectorId),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        FillScroll {
            editor.autosave?.let { autosave ->
                NoteAutosaveStrip(autosave = autosave, onTap = onTap)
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
                    NoteEditorTags(editor.tags, onTap, onChange)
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
                                    titleValue = incoming
                                    emitEdit(incoming.text, bodyValue.text)
                                },
                                singleLine = true,
                                textStyle = kitTextStyle(KitType.Hero).copy(color = Surface.ink),
                                cursorBrush = SolidColor(notesAccent.fill),
                                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("$selectorId-title")
                                    .semantics { contentDescription = KitWords.NOTE_EDITOR_TITLE },
                            )
                        }
                    }

                    NoteEditorTags(editor.tags, onTap, onChange)
                    if (!bodyEditing && bodyValue.text.isNotEmpty() && editor.rich.isNotEmpty() && bodyValue.text == editor.body) {
                        Box(Modifier.fillMaxWidth().clickable { bodyEditing = true }.testTag("$selectorId-rendered")) {
                            RoomRichText(editor.rich, onTap)
                        }
                    } else {
                        val paper = if (bodyOnly) {
                            Modifier.clip(RoundedCornerShape(22.dp)).background(Surface.card).padding(16.dp)
                        } else {
                            Modifier
                        }
                        Box(Modifier.fillMaxWidth().then(paper).heightIn(min = 140.dp).bringIntoViewRequester(caretReveal)) {
                            if (bodyValue.text.isEmpty()) {
                                KitText(KitWords.NOTE_EDITOR_BODY_HINT, KitType.Row, Surface.meta)
                            }
                            val openSuggest = editor.suggest
                            if (!editor.read_only && openSuggest != null && suggestionListOpen(openSuggest)) {
                                val cursor = bodyLayout?.let { layout ->
                                    layout.getCursorRect(bodyValue.selection.end.coerceIn(0, layout.layoutInput.text.length))
                                }
                                NoteSuggestionAtCaret(openSuggest, cursor, onTap)
                            }
                            BasicTextField(
                                value = bodyValue,
                                onValueChange = { incoming ->
                                    val edited = incoming.text != bodyValue.text
                                    bodyValue = incoming
                                    emitEdit(titleValue.text, incoming.text)
                                    if (incoming.composition == null) {
                                        checkTrigger(incoming, afterEdit = edited)
                                    }
                                },
                                textStyle = kitTextStyle(KitType.Row).copy(color = Surface.ink),
                                onTextLayout = { bodyLayout = it },
                                cursorBrush = SolidColor(notesAccent.fill),
                                visualTransformation = markdownTransformation,
                                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                                modifier = Modifier
                                    .fillMaxWidth()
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
                                            emitEdit(titleValue.text, bodyValue.text)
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

        val mentionOpen = !editor.read_only && suggestionListOpen(editor.suggest)
        if (noteMissingShown(editor, bodyValue.selection.start, mentionOpen)) {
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
            NoteFormattingBar(
                selectorId = selectorId,
                onAction = { action ->
                    val next = applyMarkdownAction(bodyValue, action)
                    bodyValue = next
                    emitEdit(titleValue.text, next.text)
                    checkTrigger(next, afterEdit = true)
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
    val isAlert = autosave.refused ||
        autosave.phase == RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_REFUSED ||
        autosave.phase == RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_CONFLICT

    // The header already says a plain save; the strip is for a refusal or a reload.
    if (LocalCanvasFills.current && !isAlert && autosave.reload_label.isEmpty()) return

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
                color = if (isAlert) StateColor.Red.text else Surface.meta,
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

private enum class MarkdownFormatAction(val key: String, val label: String) {
    HEADING("heading", KitWords.NOTE_FORMAT_HEADING),
    CHECKLIST("checklist", KitWords.NOTE_FORMAT_CHECKLIST),
    BULLET("bullet", KitWords.NOTE_FORMAT_BULLET_LIST),
    BOLD("bold", KitWords.NOTE_FORMAT_BOLD),
    ITALIC("italic", KitWords.NOTE_FORMAT_ITALIC),
    CODE("code", KitWords.NOTE_FORMAT_CODE),
    WIKI_LINK("wiki", KitWords.NOTE_FORMAT_LINK),
    MENTION("mention", KitWords.NOTE_FORMAT_MENTION),
    TAG("tag", KitWords.NOTE_ADD_TAG),
}

@Composable
private fun NoteFormattingBar(
    selectorId: String,
    onAction: (MarkdownFormatAction) -> Unit,
) {
    var styles by remember { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    Column(
        Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .testTag("$selectorId-toolbar"),
    ) {
        Row(
            Modifier.fillMaxWidth().bandGround(RoundedCornerShape(28.dp))
                .heightIn(min = 56.dp).padding(horizontal = 10.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FormatIconKey("ListChecks", MarkdownFormatAction.CHECKLIST, "$selectorId-fmt-checklist", onAction)
            Box {
                IconKeyText("Aa", KitWords.NOTE_FORMAT_STYLE, "$selectorId-fmt-style") { styles = true }
                KitMenu(expanded = styles, onDismissRequest = { styles = false }) {
                    listOf(
                        MarkdownFormatAction.HEADING,
                        MarkdownFormatAction.BULLET,
                        MarkdownFormatAction.BOLD,
                        MarkdownFormatAction.ITALIC,
                        MarkdownFormatAction.CODE,
                        MarkdownFormatAction.WIKI_LINK,
                    ).forEach { action ->
                        KitMenuItem(
                            text = { KitText(action.label, KitType.Row, Surface.ink) },
                            onClick = {
                                styles = false
                                onAction(action)
                            },
                            modifier = Modifier.testTag("$selectorId-fmt-${action.key}"),
                        )
                    }
                }
            }
            FormatTextKey("@", MarkdownFormatAction.MENTION, "$selectorId-fmt-mention", onAction)
            FormatTextKey("#", MarkdownFormatAction.TAG, "$selectorId-fmt-tag", onAction)
            IconKey("KeyboardHide", KitWords.NOTE_HIDE_KEYBOARD, "$selectorId-fmt-hide", bordered = false) { focus.clearFocus() }
        }
    }
}

@Composable
private fun IconKeyText(symbol: String, label: String, tag: String, onPress: () -> Unit) {
    Box(
        Modifier
            .size(KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(8.dp))
            .clickable(role = Role.Button, onClick = onPress)
            .testTag(tag)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        KitText(symbol, KitType.Row, Surface.ink)
    }
}

@Composable
private fun FormatTextKey(
    symbol: String,
    action: MarkdownFormatAction,
    tag: String,
    onAction: (MarkdownFormatAction) -> Unit,
    bold: Boolean = false,
    italic: Boolean = false,
) {
    Box(
        Modifier
            .size(KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(8.dp))
            .clickable { onAction(action) }
            .testTag(tag)
            .semantics {
                role = Role.Button
                contentDescription = action.label
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = symbol,
            style = kitTextStyle(KitType.Row).copy(
                fontWeight = if (bold) FontWeight.Bold else FontWeight.SemiBold,
                fontStyle = if (italic) FontStyle.Italic else FontStyle.Normal,
            ),
            color = Surface.ink,
        )
    }
}

@Composable
private fun FormatIconKey(
    iconKey: String,
    action: MarkdownFormatAction,
    tag: String,
    onAction: (MarkdownFormatAction) -> Unit,
) {
    Box(
        Modifier
            .size(KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(8.dp))
            .clickable { onAction(action) }
            .testTag(tag)
            .semantics {
                role = Role.Button
                contentDescription = action.label
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = iconKey, tint = Surface.ink, size = 18.dp)
    }
}

private fun applyMarkdownAction(current: TextFieldValue, action: MarkdownFormatAction): TextFieldValue {
    val text = current.text
    val start = current.selection.min.coerceIn(0, text.length)
    val end = current.selection.max.coerceIn(start, text.length)
    val selected = text.substring(start, end)

    return when (action) {
        MarkdownFormatAction.HEADING -> insertLinePrefix(text, start, "# ")
        MarkdownFormatAction.CHECKLIST -> insertLinePrefix(text, start, "- [ ] ")
        MarkdownFormatAction.BULLET -> insertLinePrefix(text, start, "- ")
        MarkdownFormatAction.BOLD -> wrapSelection(text, start, end, selected, "**", "**")
        MarkdownFormatAction.ITALIC -> wrapSelection(text, start, end, selected, "*", "*")
        MarkdownFormatAction.CODE -> wrapSelection(text, start, end, selected, "`", "`")
        MarkdownFormatAction.WIKI_LINK -> {
            val inserted = if (selected.isEmpty()) "[[" else "[[$selected]]"
            val updated = text.substring(0, start) + inserted + text.substring(end)
            val cursor = start + inserted.length
            TextFieldValue(updated, TextRange(cursor))
        }
        MarkdownFormatAction.MENTION, MarkdownFormatAction.TAG -> {
            val inserted = (if (action == MarkdownFormatAction.TAG) "#" else "@") + selected
            val updated = text.substring(0, start) + inserted + text.substring(end)
            val cursor = start + inserted.length
            TextFieldValue(updated, TextRange(cursor))
        }
    }
}

private fun insertLinePrefix(text: String, cursor: Int, prefix: String): TextFieldValue {
    val lineStart = text.lastIndexOf('\n', (cursor - 1).coerceAtLeast(0)).let { if (it < 0) 0 else it + 1 }
    val updated = text.substring(0, lineStart) + prefix + text.substring(lineStart)
    return TextFieldValue(updated, TextRange(cursor + prefix.length))
}

private fun wrapSelection(
    text: String,
    start: Int,
    end: Int,
    selected: String,
    open: String,
    close: String,
): TextFieldValue {
    val updated = text.substring(0, start) + open + selected + close + text.substring(end)
    val nextCursor = if (selected.isEmpty()) start + open.length else end + open.length + close.length
    return TextFieldValue(updated, TextRange(nextCursor))
}

@Composable
private fun NoteEditorContext(chips: List<RoomChip>) {
    val context = chips.filter { it.selector_id.isEmpty() && it.remove_selector_id.isEmpty() }
    if (context.isNotEmpty()) {
        FlowRow(Modifier.padding(horizontal = KitGeometry.GUTTER), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            context.forEach { dev.centraid.android.kit.StatusChipView(it) }
        }
    }
}

@Composable
private fun NoteEditorTags(tags: RoomTags?, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    if (tags != null) RoomTagsBlock(tags, onTap, onChange, Modifier.testTag("note-editor-tags"), inset = false)
}

private class MarkdownHighlightTransformation(
    private val ink: Color,
    private val meta: Color,
    private val accentText: Color,
    private val accentTint: Color,
    private val codeBg: Color,
    private val caret: IntRange,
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
                if (line.startsWith("# ")) {
                    span(SpanStyle(fontWeight = FontWeight.Bold, color = ink), lineStart, lineEnd)
                } else if (line.startsWith("- [x] ") || line.startsWith("- [X] ")) {
                    span(SpanStyle(color = meta), lineStart + 6, lineEnd)
                }
                lineStart = lineEnd + 1
            }
            applyMarkdownSpans(raw, accentText, accentTint, codeBg) { style, from, until -> span(style, from, until) }
        }
        return TransformedText(styled, markup)
    }
}

private val BOLD_REGEX = Regex("\\*\\*[^*]+\\*\\*")
private val CODE_REGEX = Regex("`[^`]+`")

private fun AnnotatedString.Builder.applyMarkdownSpans(
    raw: String,
    accentText: Color,
    accentTint: Color,
    codeBg: Color,
    place: (SpanStyle, Int, Int) -> Unit = { style, from, until -> addStyle(style, from, until) },
) {
    mentionSpans(raw).forEach { range ->
        place(mentionStyle(accentText, accentTint), range.first, range.last + 1)
    }
    BOLD_REGEX.findAll(raw).forEach { match ->
        place(SpanStyle(fontWeight = FontWeight.Bold), match.range.first, match.range.last + 1)
    }
    CODE_REGEX.findAll(raw).forEach { match ->
        place(SpanStyle(fontFamily = FontFamily.Monospace, background = codeBg), match.range.first, match.range.last + 1)
    }
}

private val NOTE_CHECK_SIZE = 20.dp

/** The round box of each checklist line, drawn over the slot its mark leaves; a tap on it flips the mark. */
private fun Modifier.noteCheckBoxes(
    markup: NoteMarkup,
    layout: () -> TextLayoutResult?,
    ring: Color,
    fill: Color,
    tick: Color,
    onToggle: (NoteCheck) -> Unit,
): Modifier = composed {
    val size = with(androidx.compose.ui.platform.LocalDensity.current) { NOTE_CHECK_SIZE.toPx() }
    fun boxes(): List<Pair<NoteCheck, androidx.compose.ui.geometry.Rect>> {
        val result = layout() ?: return emptyList()
        return markup.checks.mapNotNull { check ->
            val at = markup.originalToTransformed(check.from)
            if (at >= result.layoutInput.text.length) return@mapNotNull null
            val line = result.getBoundingBox(at)
            check to androidx.compose.ui.geometry.Rect(
                androidx.compose.ui.geometry.Offset(line.left, line.center.y - size / 2f),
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
                    drawCircle(ring, size / 2f - 0.75f * density, center, style = androidx.compose.ui.graphics.drawscope.Stroke(width = 1.5f * density))
                }
            }
        }
        .pointerInput(markup) {
            awaitEachGesture {
                val down = awaitFirstDown(pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial)
                val hit = boxes().firstOrNull { (_, box) -> box.inflate(size / 2f).contains(down.position) }?.first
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
