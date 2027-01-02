package org.centraid.android.room

import androidx.compose.ui.text.font.FontWeight
import org.centraid.android.kit.hueColor
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.Dp
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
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
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomField
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import androidx.compose.ui.text.style.TextAlign
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.design.CentraidScale
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.AppAccent
import org.centraid.android.kit.appAccent
import org.centraid.android.theme.centraidDark
import org.centraid.android.kit.grown
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.kitBorderedCard
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester

/** RoomText.max_chars is measured in Unicode scalar values by the core. */
private fun String.limitCharacters(max: Int): String {
    if (max <= 0 || length <= max || codePointCount(0, length) <= max) return this
    return substring(0, offsetByCodePoints(0, max))
}

internal class RoomTextState(initial: String, initialRev: Long = 0L) {
    var value: String by mutableStateOf(initial)
        private set

    var seq: Long = initialRev
        private set

    private var lastSentSeq: Long = initialRev

    fun onEdit(next: String, maxChars: Int = 0): Pair<String, Long>? {
        val bounded = next.limitCharacters(maxChars)
        if (bounded == value) return null
        value = bounded
        seq += 1L
        lastSentSeq = seq
        return bounded to seq
    }

    /** A composing IME update is still current input and must reach Core before the member taps Save. */
    fun onIncoming(value: TextFieldValue, maxChars: Int = 0): Pair<String, Long>? =
        onEdit(value.text, maxChars)

    /** The field empties to send what it held. Counted like an edit, so no answer to its letters fills it again. */
    fun onSent(): Long {
        value = ""
        seq += 1L
        lastSentSeq = seq
        return seq
    }

    /** What a field drawn again says once more, when the page never answered it and may have dropped it. */
    fun unanswered(acceptedSeq: Long): Pair<String, Long>? {
        if (acceptedSeq >= lastSentSeq) return null
        seq += 1L
        lastSentSeq = seq
        return value to seq
    }

    // Adopt Rust's value only when it differs and no local edit above Rust's rev is unsent.
    fun onRustUpdate(remoteValue: String, acceptedSeq: Long): Boolean {
        if (acceptedSeq < lastSentSeq) return false
        if (acceptedSeq > seq) seq = acceptedSeq
        if (remoteValue == value) return false
        value = remoteValue
        lastSentSeq = acceptedSeq
        return true
    }
}

/**
 * Each field's typing, held by the room. A field scrolled away and back is composed anew, and one rebuilt
 * from the room it last drew would take an older value and count its edits from before the ones in flight.
 */
internal class RoomTyping(val send: (selector: String, field: String, seq: Long) -> Unit) {
    private val fields = mutableMapOf<String, RoomTextState>()

    fun field(selectorId: String, value: String, acceptedSeq: Long): RoomTextState =
        fields.getOrPut(selectorId) { RoomTextState(value, acceptedSeq) }
            .also { it.onRustUpdate(value, acceptedSeq) }
}

internal val LocalRoomTyping = compositionLocalOf<RoomTyping?> { null }

@Composable
internal fun rememberRoomText(selectorId: String, value: String, acceptedSeq: Long, onChange: (RoomChange) -> Unit): RoomTextState {
    val typing = LocalRoomTyping.current
    val state = remember(selectorId) { typing?.field(selectorId, value, acceptedSeq) ?: RoomTextState(value, acceptedSeq) }
    LaunchedEffect(state) {
        state.unanswered(acceptedSeq)?.let { (text, seq) -> onChange(RoomChange(selector_id = selectorId, seq = seq, text = text)) }
    }
    LaunchedEffect(state, value, acceptedSeq) { state.onRustUpdate(value, acceptedSeq) }
    return state
}

private val CAPTURE_CIRCLE = 32.dp
private val CAPTURE_GAP = 18.dp

@Composable
internal fun captureWords(): Dp = CAPTURE_CIRCLE.grown() + CAPTURE_GAP

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RoomTextField(
    field: RoomField,
    text: RoomText,
    onChange: (RoomChange) -> Unit,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    bringIntoViewBottomInset: Dp? = 0.dp,
    editingSession: InlineEditing.Session? = null,
    finish: (() -> Unit)? = null,
    centred: Boolean = false,
) {
    val typing = LocalRoomTyping.current
    val controller = rememberRoomText(field.selector_id, text.value_, text.accepted_seq, onChange)
    var fieldValue by remember(field.selector_id) {
        mutableStateOf(TextFieldValue(text = controller.value, selection = TextRange(controller.value.length)))
    }
    LaunchedEffect(controller.value) {
        if (fieldValue.text != controller.value) {
            fieldValue = TextFieldValue(text = controller.value, selection = TextRange(controller.value.length))
        }
    }
    val submit = {
        val seq = controller.onSent()
        fieldValue = TextFieldValue()
        typing?.send(text.submit_selector_id, field.selector_id, seq) ?: onTap(text.submit_selector_id)
    }
    val focusRequester = remember(field.selector_id) { FocusRequester() }
    val reveal = remember(field.selector_id) { BringIntoViewRequester() }
    var focused by remember(field.selector_id) { mutableStateOf(false) }
    val imeBottom = WindowInsets.ime.getBottom(LocalDensity.current)
    if (editingSession != null) {
        // The IME can consume Back before BackHandler sees it.
        LaunchedEffect(editingSession, focused, imeBottom) {
            if (focused && imeBottom > 0) editingSession.sawKeyboard = true
            if (focused && imeBottom == 0 && editingSession.sawKeyboard) finish?.invoke()
        }
    }
    var fieldSize by remember(field.selector_id) { mutableStateOf(androidx.compose.ui.unit.IntSize.Zero) }
    val bottomInsetPx = with(LocalDensity.current) { bringIntoViewBottomInset?.toPx() }
    LaunchedEffect(focused, field.note, fieldValue.text.isEmpty(), imeBottom, fieldSize, bottomInsetPx) {
        if (focused && bottomInsetPx != null) {
            androidx.compose.runtime.withFrameNanos { }
            reveal.bringIntoView(
                Rect(
                    left = 0f,
                    top = 0f,
                    right = fieldSize.width.toFloat(),
                    bottom = fieldSize.height + bottomInsetPx,
                ),
            )
        }
    }
    LaunchedEffect(field.selector_id, field.focused) {
        if (field.focused) {
            runCatching { focusRequester.requestFocus() }
        }
    }

    val multiline = text.kind == RoomTextKind.ROOM_TEXT_KIND_PARAGRAPH
    val search = text.kind == RoomTextKind.ROOM_TEXT_KIND_SEARCH
    val inlineCapture = field.preview != null && field.info_selector_id.isNotEmpty()
    val bare = LocalBareField.current
    val plain = LocalFlatFields.current
    val keyboard = LocalSoftwareKeyboardController.current
    val quietNote = field.selector_id == "field/capture_notes"
    val textRung = editingSession?.type ?: if (plain && field.title) KitType.Section else if (quietNote) KitType.Meta else KitType.Row
    val keyboardOptions = when (text.kind) {
        RoomTextKind.ROOM_TEXT_KIND_EMAIL -> KeyboardOptions(
            keyboardType = KeyboardType.Email,
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
        )
        RoomTextKind.ROOM_TEXT_KIND_PHONE -> KeyboardOptions(keyboardType = KeyboardType.Phone)
        RoomTextKind.ROOM_TEXT_KIND_URL -> KeyboardOptions(
            keyboardType = KeyboardType.Uri,
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
        )
        RoomTextKind.ROOM_TEXT_KIND_NUMBER -> KeyboardOptions(keyboardType = KeyboardType.Number)
        RoomTextKind.ROOM_TEXT_KIND_PARAGRAPH -> KeyboardOptions(capitalization = KeyboardCapitalization.Sentences)
        RoomTextKind.ROOM_TEXT_KIND_SEARCH -> KeyboardOptions(
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
            imeAction = ImeAction.Search,
        )
        else -> KeyboardOptions(capitalization = KeyboardCapitalization.Sentences)
    }.let { options ->
        when {
            editingSession != null && !multiline -> options.copy(imeAction = ImeAction.Done)
            inlineCapture -> options.copy(imeAction = ImeAction.Next)
            text.submit_selector_id.isNotEmpty() -> options.copy(imeAction = ImeAction.Done)
            plain && !multiline -> options.copy(imeAction = if (LocalLastField.current) ImeAction.Done else ImeAction.Next)
            else -> options
        }
    }

    val shape = RoundedCornerShape(if (text.compact) CentraidScale.cardRadius.dp else KitGeometry.RADIUS)
    val borderColor = when {
        field.error.isNotEmpty() -> StateColor.Red.text
        text.compact -> Color.Transparent
        else -> Surface.border
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .then(
                if (plain) Modifier.pointerInput(focusRequester, keyboard) {
                    detectTapGestures {
                        focusRequester.requestFocus()
                        keyboard?.show()
                    }
                } else Modifier,
            )
            .bringIntoViewRequester(reveal)
            .onSizeChanged { fieldSize = it }
            .testTag(field.selector_id),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        // A unit field reads along one line: "Every [2] weeks".
        val unit = field.suffix.isNotEmpty()
        val rowMode = text.row
        if (field.label.isNotEmpty() && !bare && !unit && !rowMode && !LocalLabelHidden.current && !(plain && field.preview != null && !inlineCapture)) {
            KitText(field.label, KitType.Meta, Surface.meta, Modifier.clearAndSetSemantics {})
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(if (inlineCapture) CAPTURE_GAP else 8.dp),
        ) {
        if ((unit || rowMode) && field.label.isNotEmpty()) KitText(field.label, KitType.Row, Surface.ink)
        if (unit) Spacer(Modifier.weight(1f))
        field.preview?.let { glyph ->
            if (inlineCapture) {
                Box(Modifier.width(CAPTURE_CIRCLE.grown()), contentAlignment = Alignment.Center) {
                    Box(Modifier.size(22.dp.grown()).border(1.5.dp, appAccent().fill, CircleShape))
                }
            } else {
                Box(
                    Modifier.size(KitGeometry.ROW_MIN).clip(CircleShape).background(Surface.fill),
                    contentAlignment = Alignment.Center,
                ) {
                    if (glyph.icon.isEmpty()) {
                        Box(Modifier.size(14.dp).clip(CircleShape).background(hueColor(glyph.hue_key)))
                    } else {
                        CentraidIcon(glyph.icon, tint = hueColor(glyph.hue_key), size = 22.dp)
                    }
                }
            }
        }
        Box(
            modifier = Modifier
                .then(if (unit) Modifier.width(64.dp).clip(RoundedCornerShape(10.dp)).background(Surface.fill) else Modifier.weight(1f))
                .heightIn(
                    min = when {
                        editingSession != null -> 48.dp
                        bare -> 32.dp
                        unit -> 36.dp
                        rowMode -> KitGeometry.ROW_MIN
                        plain && field.label.isNotEmpty() -> 32.dp
                        quietNote -> 0.dp
                        multiline && (text.compact || text.lines > 0) -> KitGeometry.ROW_MIN
                        multiline -> 96.dp
                        else -> KitGeometry.ROW_MIN
                    },
                )
                .then(
                    if (bare) {
                        val line = appAccent().fill
                        Modifier.drawBehind {
                            val stroke = 1.5.dp.toPx()
                            drawLine(line, Offset(0f, size.height - stroke / 2), Offset(size.width, size.height - stroke / 2), stroke)
                        }
                    } else if (inlineCapture || plain || rowMode) Modifier
                    else Modifier.kitBorderedCard(shape, borderColor).padding(horizontal = KitGeometry.CARD_INSET, vertical = 10.dp),
                ),
            contentAlignment = when {
                unit -> Alignment.Center
                rowMode -> Alignment.CenterEnd
                inlineCapture || LocalLabelHidden.current || field.preview != null -> Alignment.CenterStart
                else -> Alignment.TopStart
            },
        ) {
            val inset = if (search) 26.dp else 0.dp
            if (search) {
                CentraidIcon(
                    "Search",
                    tint = Surface.meta,
                    size = 18.dp,
                    modifier = Modifier.align(Alignment.CenterStart),
                )
            }
            if (fieldValue.text.isEmpty() && field.hint.isNotEmpty()) {
                Text(
                    field.hint,
                    Modifier.padding(start = inset),
                    color = Surface.meta,
                    style = kitTextStyle(textRung).copy(fontWeight = FontWeight.Normal),
                )
            }
            BasicTextField(
                value = fieldValue,
                onValueChange = { incoming ->
                    val max = text.max_chars
                    val nextText = incoming.text.limitCharacters(max)
                    val clamped = if (nextText == incoming.text) incoming else incoming.copy(
                        text = nextText,
                        selection = TextRange(
                            incoming.selection.start.coerceAtMost(nextText.length),
                            incoming.selection.end.coerceAtMost(nextText.length),
                        ),
                    )
                    fieldValue = clamped
                    controller.onIncoming(clamped)?.let { (committed, seq) ->
                        onChange(
                            RoomChange(
                                selector_id = field.selector_id,
                                seq = seq,
                                text = committed,
                            ),
                        )
                    }
                },
                singleLine = !multiline,
                minLines = text.lines.coerceAtLeast(1),
                maxLines = if (text.lines > 0) text.lines else if (multiline) Int.MAX_VALUE else 1,
                visualTransformation = lineTint(text, mention = appAccent("people"), read = appAccent(), dark = centraidDark()),
                textStyle = kitTextStyle(textRung).copy(color = if (quietNote) Surface.meta else Surface.ink, textAlign = if (rowMode) TextAlign.End else if (unit || centred) TextAlign.Center else TextAlign.Unspecified),
                cursorBrush = SolidColor(Surface.ink),
                keyboardOptions = keyboardOptions,
                keyboardActions = KeyboardActions(
                    onDone = when {
                        finish != null -> ({ finish() })
                        text.submit_selector_id.isNotEmpty() -> ({ submit() })
                        else -> null
                    },
                    onNext = if (!inlineCapture) null else ({
                        submit()
                        focusRequester.requestFocus()
                    }),
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = inset, end = if (field.info_selector_id.isEmpty()) 0.dp else 48.dp)
                    .focusRequester(focusRequester)
                    .onFocusChanged {
                        val lost = focused && !it.isFocused
                        focused = it.isFocused
                        if (lost) finish?.invoke()
                    }
                    .testTag("${field.selector_id}-input")
                    .semantics {
                        if (field.label.isNotEmpty()) contentDescription = field.label
                        if (field.error.isNotEmpty()) error(field.error)
                    },
            )
            if (field.info_selector_id.isNotEmpty()) {
                Box(
                    Modifier
                        .align(Alignment.CenterEnd)
                        .size(48.dp)
                        .clickable(role = Role.Button) { onTap(field.info_selector_id) }
                        .semantics { contentDescription = field.info_label }
                        .testTag(field.info_selector_id),
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon("Info", tint = appAccent("").fill, size = 20.dp)
                }
            }
        }
        if (unit) KitText(field.suffix, KitType.Row, Surface.ink)
        }
        if (text.chips.isNotEmpty()) {
            FlowRow(Modifier.then(if (inlineCapture) Modifier.padding(start = captureWords()) else Modifier)) {
                text.chips.forEach { chip -> TagChip(chip, onTap, onCard = inlineCapture || plain) }
            }
        }
        val suggest = text.suggest
        if (!bare && suggest != null && suggestionListOpen(suggest)) {
            KitSuggestionList(suggest = suggest, tagPrefix = "${field.selector_id}-suggest", onTap = onTap)
        }
        if (field.note.isNotEmpty() && fieldValue.text.isNotEmpty()) {
            KitText(
                field.note,
                KitType.Meta,
                Surface.meta,
                Modifier
                    .then(if (inlineCapture) Modifier.padding(start = captureWords()) else Modifier)
                    .testTag("${field.selector_id}-note"),
            )
        }
        if (field.error.isNotEmpty()) {
            Text(
                field.error,
                style = kitTextStyle(KitType.Meta),
                color = StateColor.Red.text,
                modifier = Modifier.testTag("${field.selector_id}-error"),
            )
        }
    }
}

/** Mentions and `#tags` in the one chip style the note editor wears, and the app's tint behind the words the core read. */
private fun lineTint(text: RoomText, mention: AppAccent, read: AppAccent, dark: Boolean): VisualTransformation {
    if (text.suggest == null && text.read_words.isEmpty()) return VisualTransformation.None
    return VisualTransformation { typed ->
        val styled = androidx.compose.ui.text.buildAnnotatedString {
            append(typed)
            if (text.suggest != null) {
                mentionSpans(typed.text).forEach { addStyle(mentionStyle(mention.text, mention.tint ?: mention.wash(dark)), it.first, it.last + 1) }
            }
            text.read_words.forEach { words ->
                val at = typed.text.lastIndexOf(words)
                if (at >= 0) addStyle(SpanStyle(background = read.tint ?: read.wash(dark)), at, at + words.length)
            }
        }
        TransformedText(styled, OffsetMapping.Identity)
    }
}
