package dev.centraid.android.kit

import androidx.compose.foundation.background
import dev.centraid.android.theme.centraidDark
import androidx.compose.foundation.border
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomTone
import dev.centraid.android.theme.centraidColor
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.SpanStyle
import dev.centraid.android.theme.centraidType

/**
 * THE ONE ROW SHAPE (hand-off v17: "one row shape per app reused by every list
 * in it"). Title over meta, a trailing figure or word inked by [trailingTone],
 * its [chips] in draw order, the 2px hue rule at inline-start when [hueKey]
 * names a party hue, 44dp minimum.
 *
 * [a11y] replaces what the row says when set (a row is one stop, not four);
 * otherwise the visible words are merged. [pending] draws the trailing
 * `Saving` word — a write in flight on this row. [accessory] is the one slot
 * for per-row controls (Trash's Restore / Delete forever).
 */
@Composable
public fun CentraidRow(
    title: String,
    modifier: Modifier = Modifier,
    meta: String = "",
    /** One line of the body under the title, above [meta] (Notes). */
    snippet: String = "",
    trailing: String = "",
    trailingNote: String = "",
    trailingTone: RoomTone = RoomTone.ROOM_TONE_UNSPECIFIED,
    chips: List<RoomChip> = emptyList(),
    hueKey: String = "",
    dimmed: Boolean = false,
    pending: Boolean = false,
    pendingLabel: String = KitWords.PENDING,
    a11y: String = "",
    testTag: String = "kit-row",
    onTap: (() -> Unit)? = null,
    metaRuns: androidx.compose.ui.text.AnnotatedString? = null,
    /** The meta as parts (see [MetaLine]); when set it replaces [meta]. [metaAccented] parts take the app's colour. */
    metaParts: List<String> = emptyList(),
    metaAccented: List<String> = emptyList(),
    /** The hairline under the row; a row that stands on a tile of its own has none, so the tile's corner is whole. */
    hairline: Boolean = true,
    accessory: (@Composable RowScope.() -> Unit)? = null,
) {
    val titleInk = if (dimmed) Surface.meta else Surface.ink
    val softInk = Surface.meta
    val line = Surface.line
    // A CHIP ALONE goes under the title too (#1202): beside it the subtitle was left a sliver and cut.
    val stackTrailing = rememberLargestText() && (trailing.isNotEmpty() || pending || chips.isNotEmpty())
    val chipUnderFigure = trailing.isNotEmpty() && chips.isNotEmpty()
    // THE FIGURE with its chip and sub-label, the ends aligned to [align].
    @Composable
    fun ColumnScope.TrailingFigure(align: Alignment.Horizontal) {
        if (trailing.isNotEmpty()) {
            val figureInk = if (dimmed) titleInk else toneInk(trailingTone, neutral = "text")
            Text(
                trailing,
                style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                color = figureInk,
                textAlign = if (align == Alignment.End) TextAlign.End else TextAlign.Start,
                maxLines = if (stackTrailing) 2 else 1,
            )
        }
        if (chipUnderFigure && !stackTrailing) {
            Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                chips.forEach { chip -> StatusChipView(chip) }
            }
        }
        val note = if (pending) pendingLabel else trailingNote
        if (note.isNotEmpty()) {
            KitText(note, KitType.Meta, softInk, Modifier, maxLines = if (stackTrailing) 2 else 1)
        }
    }
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = KitGeometry.ROW_MIN)
                .then(if (onTap != null) Modifier.clickable(onClick = onTap) else Modifier)
                .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
                .testTag(testTag)
                .then(
                    when {
                        accessory != null -> Modifier.semantics(mergeDescendants = false) { }
                        a11y.isNotEmpty() -> Modifier.clearAndSetSemantics {
                            contentDescription = a11y
                            if (onTap != null) role = Role.Button
                        }
                        else -> Modifier.semantics(mergeDescendants = true) {
                            if (onTap != null) role = Role.Button
                        }
                    },
                ),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (hueKey.isNotEmpty()) {
                Box(
                    Modifier
                        .padding(end = 10.dp)
                        .width(2.dp)
                        .height(28.dp)
                        .clip(RoundedCornerShape(1.dp))
                        .background(hueColor(hueKey)),
                )
            }
            Column(Modifier.weight(1f)) {
                KitText(title, KitType.Row, titleInk, maxLines = 2)
                if (snippet.isNotEmpty()) {
                    KitText(snippet, KitType.Meta, Surface.body, maxLines = 1)
                }
                // [metaRuns] is the same line with spans a machine marked (a
                // search snippet's matches); it replaces [meta] when set.
                if (metaRuns != null && metaRuns.isNotEmpty()) {
                    Text(
                        metaRuns,
                        style = kitTextStyle(KitType.Meta),
                        color = softInk,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else if (metaParts.any { it.isNotEmpty() } || metaAccented.isNotEmpty()) {
                    MetaLine(metaParts, metaAccented)
                } else if (meta.isNotEmpty()) {
                    KitText(meta, KitType.Meta, softInk, maxLines = if (rememberLargestText()) 4 else 2)
                }
                if (stackTrailing) {
                    chips.forEach { chip -> StatusChipView(chip, Modifier.padding(top = 4.dp)) }
                    Column(Modifier.padding(top = 2.dp), horizontalAlignment = Alignment.Start) {
                        TrailingFigure(Alignment.Start)
                    }
                }
            }
            // THE MONEY BOARDS' TRAILING COLUMN: a figure with its state chip UNDER it; a chip
            // alone stays beside the title. AT THE LARGEST TEXT the whole column goes under the
            // title (#1202), so the figure keeps its width: beside it the title was left a few
            // letters wide and the figure was cut.
            if (!chipUnderFigure && !stackTrailing) {
                chips.forEach { chip -> StatusChipView(chip, Modifier.padding(start = 8.dp)) }
            }
            if (!stackTrailing && (trailing.isNotEmpty() || pending)) {
                // THE FIGURE: right-aligned, with its sub-label under it.
                Column(Modifier.padding(start = 8.dp), horizontalAlignment = Alignment.End) {
                    TrailingFigure(Alignment.End)
                }
            }
            accessory?.invoke(this)
        }
        // THE HAIRLINE starts at the text, not at the edge.
        if (hairline) {
            Spacer(Modifier.padding(start = KitGeometry.GUTTER).fillMaxWidth().height(KitGeometry.HAIRLINE).background(line))
        }
    }
}

/**
 * A META LINE OF PARTS (#1202): the parts joined by a dot while they fit on one line, and one part
 * to a line when they do not, so a separator never dangles at a line's end and a part never
 * breaks at its own spaces ("Last / touch 30 days ago"). [accented] parts are set in the app's
 * colour. Each part is split on its own dots, so a part Rust already joined stays a unit each.
 */
@Composable
public fun MetaLine(
    parts: List<String>,
    accented: List<String> = emptyList(),
    modifier: Modifier = Modifier,
    lines: Int = 3,
) {
    val plain = parts.flatMap { it.split(" · ") }.filter { it.isNotEmpty() }
    val marked = accented.filter { it.isNotEmpty() }
    val accent = appAccent().text
    val soft = Surface.meta
    var stacked by remember(plain, marked) { mutableStateOf(false) }
    val style = kitTextStyle(KitType.Meta)
    if (!stacked) {
        val joined = buildAnnotatedString {
            withStyle(SpanStyle(color = soft)) { append(plain.joinToString(" · ")) }
            marked.forEach { part ->
                if (length > 0) withStyle(SpanStyle(color = soft)) { append(" · ") }
                withStyle(SpanStyle(color = accent)) { append(part) }
            }
        }
        Text(
            joined,
            style = style,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Clip,
            onTextLayout = { if (it.hasVisualOverflow) stacked = true },
            modifier = modifier,
        )
    } else {
        Column(modifier) {
            (plain.map { it to false } + marked.map { it to true }).take(lines).forEach { (part, accented) ->
                // A PART IS NEVER CUT (#1202): one word (an address, a username, an email) has nowhere
                // to wrap and shrinks to fit its line; a part of several words wraps by word.
                val ink = if (accented) accent else soft
                if (part.contains(' ')) {
                    Text(part, style = style, color = ink, maxLines = 3)
                } else {
                    BasicText(
                        part,
                        style = style.copy(color = ink),
                        maxLines = 1,
                        softWrap = false,
                        autoSize = TextAutoSize.StepBased(minFontSize = style.fontSize * 0.5f, maxFontSize = style.fontSize),
                    )
                }
            }
        }
    }
}

@Composable
public fun StatusChipView(chip: RoomChip, modifier: Modifier = Modifier) {
    if (chip.label.isEmpty()) return
    val tagged = modifier.testTag("kit-chip")
    when (chip.tone) {
        RoomTone.ROOM_TONE_SEAM, RoomTone.ROOM_TONE_WARNING -> KitBadge(chip.label, StateColor.Amber, tagged)
        RoomTone.ROOM_TONE_NET -> KitBadge(chip.label, StateColor.Green, tagged)
        RoomTone.ROOM_TONE_ALERT -> KitBadge(chip.label, StateColor.Red, tagged)
        RoomTone.ROOM_TONE_ACCENT -> {
            val accent = appAccent()
            KitText(
                chip.label,
                KitType.Badge,
                accent.text,
                tagged
                    .clip(RoundedCornerShape(KitBadgeRadius))
                    .background(accent.tint ?: accent.wash(centraidDark()))
                    .padding(horizontal = 6.dp, vertical = 3.dp),
                maxLines = 1,
            )
        }
        else -> KitText(
            chip.label,
            KitType.Badge,
            Surface.meta,
            tagged
                .clip(RoundedCornerShape(KitBadgeRadius))
                .background(Surface.fill)
                .padding(horizontal = 6.dp, vertical = 3.dp),
            maxLines = 1,
        )
    }
}

@Composable
public fun toneInk(tone: RoomTone, neutral: String): Color = when (tone) {
    RoomTone.ROOM_TONE_SEAM, RoomTone.ROOM_TONE_WARNING -> StateColor.Amber.text
    RoomTone.ROOM_TONE_NET -> StateColor.Green.text
    else -> if (neutral == "text") Surface.ink else Surface.meta
}

/** THE SECTION HEAD: a title, its count, and one text verb. */
@Composable
public fun SectionHeader(
    head: SectionHead,
    modifier: Modifier = Modifier,
    /** The board's sentence-case head (Catch up's piles): the row rung in semibold, not 12pt capitals. */
    sentenceCase: Boolean = false,
    onVerb: (() -> Unit)? = null,
) {
    // THE VERB UNDER THE TITLE AT THE LARGEST TEXT (#1202): beside it, a long title was left a
    // column a few letters wide.
    val stacked = rememberLargestText() && head.verb_label.isNotEmpty() && onVerb != null
    val titleAt = Modifier.semantics { heading() }
    val count = head.count
    val title = if (count != null) "${head.title} · $count" else head.title
    val titleView: @Composable (Modifier) -> Unit = { m ->
        if (sentenceCase) {
            Text(
                title,
                style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                color = Surface.meta,
                modifier = m.then(titleAt),
            )
        } else {
            KitText(title, KitType.Group, Surface.meta, m.then(titleAt))
        }
    }
    val verbView: @Composable () -> Unit = {
        if (head.verb_label.isNotEmpty() && onVerb != null) {
            Text(
                head.verb_label,
                style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                color = appAccent().text,
                modifier = Modifier
                    .heightIn(min = 36.dp)
                    .clip(RoundedCornerShape(KitGeometry.RADIUS))
                    .clickable(onClick = onVerb)
                    .padding(horizontal = 8.dp, vertical = 9.dp)
                    .semantics { role = Role.Button },
            )
        }
    }
    val frame = modifier
        .fillMaxWidth()
        .padding(start = KitGeometry.GUTTER, end = 8.dp, top = 20.dp, bottom = 4.dp)
        .testTag("kit-section")
    if (stacked) {
        Column(frame) {
            titleView(Modifier)
            verbView()
        }
    } else {
        Row(frame, verticalAlignment = Alignment.CenterVertically) {
            titleView(Modifier.weight(1f))
            verbView()
        }
    }
}

/**
 * "SHOW MORE" at the foot of a paged list: drawn while there is a next page,
 * quiet while the page is on its way. The member pulls the next page; nothing
 * pages on its own.
 */
@Composable
public fun ShowMoreFooter(
    visible: Boolean,
    loading: Boolean,
    onMore: () -> Unit,
    modifier: Modifier = Modifier,
    label: String = KitWords.SHOW_MORE,
    loadingLabel: String = KitWords.LOADING_MORE,
) {
    if (!visible) return
    Box(modifier.fillMaxWidth().padding(KitGeometry.GUTTER), contentAlignment = Alignment.Center) {
        if (loading) {
            Text(loadingLabel, style = centraidType("annotLabel"), color = centraidColor("textFaint"))
        } else {
            OutlineButton(label = label, testTag = "kit-show-more", onPress = onMore)
        }
    }
}

/** THE FIELD ROW: key, value, and a note under them. Read-only. */
@Composable
public fun FieldRow(key: String, value: String, modifier: Modifier = Modifier, note: String = "") {
    Column(
        modifier
            .fillMaxWidth()
            .heightIn(min = KitGeometry.ROW_MIN)
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .semantics(mergeDescendants = true) { },
    ) {
        Text(key, style = centraidType("eyebrow"), color = centraidColor("textSoft"))
        Text(value, style = centraidType("body"), color = centraidColor("text"))
        if (note.isNotEmpty()) Text(note, style = centraidType("annotLabel"), color = centraidColor("textFaint"))
    }
}

/**
 * EDITOR TEXT THAT CANNOT DROP A KEYSTROKE.
 *
 * The member's typing lives HERE, not in the machine's state: a field whose
 * value round-tripped through an event and a reduce would lose every character
 * typed while the last one was in flight. The machine's value replaces the
 * local text only when [reload] changes to a non-null value — the state's own
 * "this came from the vault" signal (for an autosave editor: the baseline,
 * while the phase is CLEAN) — AND the value is not an echo of this field's own
 * typing ([TypedText]): a save that lands mid-typing carries an older draft,
 * and taking it back dropped every keystroke since (#1047 walk, B1).
 */
public class EditorText internal constructor(
    public val text: MutableState<String>,
    private val typed: TypedText,
) {
    /** The member typed [next]: `true` when it is to be sent as the edit. */
    public fun edited(next: String): Boolean {
        text.value = next
        return typed.edited(next)
    }

    /** The machine says [value]; the local text follows only when it is not an echo. */
    public fun heard(value: String, open: Boolean = true) {
        typed.answer(value, shown = text.value, open = open)?.let { text.value = it }
    }
}

@Composable
public fun rememberEditorText(value: String, reload: Any?): EditorText {
    val editor = remember { EditorText(mutableStateOf(value), TypedText(value)) }
    val lastReload = remember { arrayOfNulls<Any?>(1) }
    val open = reload != null && reload != lastReload[0]
    lastReload[0] = reload
    editor.heard(value, open)
    return editor
}

/**
 * A FIELD WITH NO RELOAD SIGNAL (a search term, a quick add): the local text
 * follows every value the machine says that is not an echo of its typing — a
 * clear after submit, a close, words handed in — and never a late echo.
 */
@Composable
public fun rememberFollowedText(value: String): EditorText {
    val editor = remember { EditorText(mutableStateOf(value), TypedText(value)) }
    editor.heard(value)
    return editor
}

/**
 * AN EDITABLE FIELD ROW: key over a bare text field. [onEdit] is sent only for
 * a difference from [value], from local text held by [rememberEditorText].
 *
 * [imeNext] says another text field follows directly below: the keyboard's action is Next and moves
 * focus to it (#1202), where a field that ends the form keeps Done and closes the keyboard.
 */
@Composable
public fun EditableFieldRow(
    key: String,
    value: String,
    reload: Any?,
    onEdit: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    singleLine: Boolean = true,
    style: String = "body",
    testTag: String = "kit-field",
    onNext: (() -> Unit)? = null,
    imeNext: Boolean = false,
) {
    val editor = rememberEditorText(value, reload)
    val focus = LocalFocusManager.current
    val text = editor.text
    // A FIELD WRAPS at the largest text (#1202): a one-line field clipped the words at its edge. Return
    // still finishes (or moves on) rather than adding a line.
    val wraps = singleLine && rememberLargestText()
    Column(modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp)) {
        if (key.isNotEmpty()) Text(key, style = centraidType("eyebrow"), color = centraidColor("textSoft"))
        Box(Modifier.fillMaxWidth().heightIn(min = 36.dp), contentAlignment = Alignment.CenterStart) {
            if (text.value.isEmpty() && placeholder.isNotEmpty()) {
                Text(
                    placeholder,
                    style = centraidType(style),
                    color = centraidColor("textFaint"),
                    modifier = Modifier.clearAndSetSemantics { },
                )
            }
            BasicTextField(
                value = text.value,
                onValueChange = { next -> if (editor.edited(next)) onEdit(next) },
                singleLine = singleLine && !wraps,
                // RETURN LEAVES THE FIELD for the next one (the note's title hands focus to its body).
                keyboardOptions = when {
                    onNext != null || imeNext -> KeyboardOptions(imeAction = ImeAction.Next)
                    wraps -> KeyboardOptions(imeAction = ImeAction.Done)
                    else -> KeyboardOptions.Default
                },
                keyboardActions = KeyboardActions(
                    onNext = { onNext?.invoke() ?: focus.moveFocus(FocusDirection.Down) },
                ),
                textStyle = centraidType(style).copy(color = centraidColor("text")),
                cursorBrush = SolidColor(centraidColor("text")),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag(testTag)
                    .semantics { contentDescription = key.ifEmpty { placeholder } },
            )
        }
    }
}

/** A CHOICE FIELD ROW: key and the current value; a tap opens the choice sheet. */
@Composable
public fun ChoiceFieldRow(
    key: String,
    value: String,
    onTap: () -> Unit,
    modifier: Modifier = Modifier,
    testTag: String = "kit-choice",
) {
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = KitGeometry.ROW_MIN)
            .clickable(onClick = onTap)
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .testTag(testTag)
            .clearAndSetSemantics {
                contentDescription = "$key, $value"
                role = Role.Button
            },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(key, style = centraidType("body"), color = centraidColor("textSoft"), modifier = Modifier.weight(1f))
        Text(value, style = centraidType("body"), color = centraidColor("text"))
        CentraidIcon(
            iconKey = "ChevronRight",
            tint = centraidColor("textFaint"),
            size = 16.dp,
            modifier = Modifier.padding(start = 6.dp),
        )
    }
}

// Party hues below.

/**
 * A party hue to its colour. The state carries either the theme's colour role
 * itself (`cRose` — People) or a wheel key (`rose`), and both
 * draw the same role. An unknown value draws slate, the neutral for "no party".
 */
@Composable
public fun hueColor(key: String): Color {
    val role = when {
        key in PARTY_ROLES -> key
        key in PARTY_HUES -> "c" + key.replaceFirstChar { it.uppercase() }
        else -> "cSlate"
    }
    return centraidColor(role)
}

/** The eight party hues (`IDENTITY_HUE_KEYS` in `crates/design`). */
private val PARTY_HUES: Set<String> =
    setOf("rose", "amber", "ochre", "forest", "teal", "slate", "indigo", "violet")

/** The same eight, as the theme's colour roles. */
private val PARTY_ROLES: Set<String> = PARTY_HUES.mapTo(mutableSetOf()) { "c" + it.replaceFirstChar(Char::uppercaseChar) }



