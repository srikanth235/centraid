package dev.centraid.android.kit

import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.shape.CircleShape
import dev.centraid.android.R
import androidx.compose.foundation.background
import dev.centraid.android.theme.centraidDark
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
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
    /** The title in state red: the row's tap ends something, behind a confirm (Disconnect Photos). */
    destructive: Boolean = false,
    /** The title in the app's colour: the row adds to the list it closes (My lists' New list). */
    adds: Boolean = false,
    trailing: String = "",
    trailingFigure: Boolean = false,
    trailingNote: String = "",
    /** Words on the figure's line, in meta ("of ₹23,200"). */
    trailingRest: String = "",
    /** A plan bar under the row, in basis points of the plan. */
    barBp: Int? = null,
    trailingTone: RoomTone = RoomTone.ROOM_TONE_UNSPECIFIED,
    chips: List<RoomChip> = emptyList(),
    chipsInline: Boolean = false,
    hueKey: String = "",
    metaTone: RoomTone = RoomTone.ROOM_TONE_UNSPECIFIED,
    starred: Boolean = false,
    dimmed: Boolean = false,
    pending: Boolean = false,
    pendingLabel: String = KitWords.PENDING,
    a11y: String = "",
    testTag: String = "kit-row",
    onTap: (() -> Unit)? = null,
    metaRuns: androidx.compose.ui.text.AnnotatedString? = null,
    titleRuns: androidx.compose.ui.text.AnnotatedString? = null,
    titleMono: Boolean = false,
    titleStrong: Boolean = false,
    snippetRuns: androidx.compose.ui.text.AnnotatedString? = null,
    /** The meta as parts (see [MetaLine]); when set it replaces [meta]. [metaAccented] parts take the app's colour. */
    metaParts: List<String> = emptyList(),
    metaAccented: List<String> = emptyList(),
    /** The hairline under the row; a row that stands on a tile of its own has none, so the tile's corner is whole. */
    hairline: Boolean = true,
    /** The trailing words as their own control (a version row's Restore). */
    onTrailing: (() -> Unit)? = null,
    /** A glyph beside the meta line (a repeat). */
    metaGlyph: String = "",
    picked: Boolean? = null,
    accessory: (@Composable RowScope.() -> Unit)? = null,
) {
    val titleInk = when {
        destructive -> StateColor.Red.text
        adds -> appAccent().text
        dimmed -> Surface.meta
        else -> Surface.ink
    }
    // Meta ink is under 4.5:1 on the tonal ground, so a grouped row takes body ink.
    val softInk = if (LocalRowGround.current != null) Surface.body else Surface.meta
    val metaInk = if (metaTone == RoomTone.ROOM_TONE_ALERT) StateColor.Red.text else softInk
    val line = Surface.line
    val titleStyle = kitTextStyle(if (titleStrong) KitType.Key else KitType.Row)
        .let { if (LocalRowGround.current == Surface.fill) it.copy(fontWeight = FontWeight.Medium) else it }
        .let { if (titleMono) it.copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace) else it }
    val trailingChips = if (chipsInline) emptyList() else chips
    // A CHIP ALONE goes under the title too (#1202): beside it the subtitle was left a sliver and cut.
    val stackTrailing = rememberLargestText() && (trailing.isNotEmpty() || pending || trailingChips.isNotEmpty())
    val chipUnderFigure = trailing.isNotEmpty() && trailingChips.isNotEmpty()
    // The trailing words stand on the title's line, so the meta line below has the row's whole width.
    val trailingOnTitle = !stackTrailing && trailing.isNotEmpty() && onTrailing == null &&
        trailingChips.isEmpty() && !pending && trailingNote.isEmpty()
    val metaLines = if (rememberLargestText()) 4 else 2
    // THE FIGURE with its chip and sub-label, the ends aligned to [align].
    @Composable
    fun ColumnScope.TrailingFigure(align: Alignment.Horizontal) {
        if (trailing.isNotEmpty() && onTrailing != null) {
            KitLink(label = trailing, onClick = onTrailing, modifier = if (align == Alignment.Start) Modifier.offset(x = (-8).dp) else Modifier)
        } else if (trailing.isNotEmpty()) {
            // A trailing WORD with no tone ("Current", "Yesterday") is meta, not a figure.
            val word = !trailingFigure && (trailingTone == RoomTone.ROOM_TONE_UNSPECIFIED || trailingTone == RoomTone.ROOM_TONE_NEUTRAL)
            val figureInk = if (dimmed) titleInk else if (word) softInk else toneInk(trailingTone, neutral = "text")
            Text(
                buildAnnotatedString {
                    append(trailing)
                    if (trailingRest.isNotEmpty()) {
                        withStyle(SpanStyle(color = softInk, fontWeight = FontWeight.Normal)) { append(" $trailingRest") }
                    }
                },
                // A tally in the app's colour ("2 of 5 done") is a note beside the title, not its rival.
                style = kitTextStyle(if (word || (trailingTone == RoomTone.ROOM_TONE_ACCENT && !trailingFigure && LocalRowGround.current == null)) KitType.Meta else KitType.Row)
                    .copy(fontWeight = if (word) FontWeight.Normal else FontWeight.SemiBold, fontFeatureSettings = if (trailingFigure) "tnum" else null),
                color = figureInk,
                modifier = if (trailingTone == RoomTone.ROOM_TONE_ACCENT && !trailingFigure && LocalRowGround.current == null) {
                    Modifier.background(Surface.card, RoundedCornerShape(10.dp)).padding(horizontal = 10.dp, vertical = 3.dp)
                } else {
                    Modifier
                },
                textAlign = if (align == Alignment.End) TextAlign.End else TextAlign.Start,
                maxLines = if (stackTrailing) 2 else 1,
            )
        }
        if (chipUnderFigure && !stackTrailing) {
            Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                trailingChips.forEach { chip -> StatusChipView(chip) }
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
                            picked?.let { selected = it }
                        }
                        else -> Modifier.semantics(mergeDescendants = true) {
                            if (onTap != null) role = Role.Button
                            picked?.let { selected = it }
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
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (titleRuns != null) {
                            Text(titleRuns, style = titleStyle, color = titleInk, maxLines = if (rememberLargestText()) Int.MAX_VALUE else 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        } else {
                            Text(title, style = titleStyle, color = titleInk, maxLines = if (rememberLargestText()) Int.MAX_VALUE else 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        }
                        if (starred) CentraidIcon("Star", tint = appAccent().text, size = 14.dp.grown(), solid = true)
                    }
                    if (trailingOnTitle) {
                        Column(Modifier.padding(start = 8.dp), horizontalAlignment = Alignment.End) { TrailingFigure(Alignment.End) }
                    }
                }
                if (snippet.isNotEmpty()) {
                    if (snippetRuns != null) {
                        Text(snippetRuns, style = kitTextStyle(KitType.Meta), color = Surface.body, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    } else {
                        KitText(snippet, KitType.Meta, Surface.body, maxLines = 1)
                    }
                }
                // [metaRuns] is the same line with spans a machine marked (a
                // search snippet's matches); it replaces [meta] when set.
                @OptIn(ExperimentalLayoutApi::class)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    if (metaGlyph.isNotEmpty()) CentraidIcon(metaGlyph, tint = metaInk, size = 12.dp.grown())
                    if (metaRuns != null && metaRuns.isNotEmpty()) {
                        Text(
                            metaRuns,
                            style = kitTextStyle(KitType.Meta),
                            color = metaInk,
                            maxLines = if (rememberLargestText()) 4 else 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    } else if (metaParts.any { it.isNotEmpty() } || metaAccented.isNotEmpty()) {
                        MetaLine(metaParts, metaAccented, ink = metaInk, lines = metaLines)
                    } else if (meta.contains(" · ")) {
                        MetaLine(listOf(meta), ink = metaInk, lines = metaLines)
                    } else if (meta.isNotEmpty()) {
                        KitText(meta, KitType.Meta, metaInk, maxLines = metaLines)
                    }
                    if (chipsInline) chips.forEach { StatusChipView(it) }
                }
                if (stackTrailing) {
                    trailingChips.forEach { chip -> StatusChipView(chip, Modifier.padding(top = 4.dp)) }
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
                trailingChips.forEach { chip -> StatusChipView(chip, Modifier.align(Alignment.Top).padding(start = 8.dp, top = 2.dp)) }
            }
            if (!stackTrailing && !trailingOnTitle && (trailing.isNotEmpty() || pending)) {
                // THE FIGURE: right-aligned, with its sub-label under it.
                Column(
                    Modifier.padding(start = 8.dp).then(
                        if (trailingTone == RoomTone.ROOM_TONE_ACCENT && !trailingFigure) Modifier.align(Alignment.Top) else Modifier,
                    ),
                    horizontalAlignment = Alignment.End,
                ) {
                    TrailingFigure(Alignment.End)
                }
            }
            accessory?.invoke(this)
        }
        if (barBp != null) {
            val accent = appAccent()
            val track = accent.tint ?: accent.wash(centraidDark())
            Box(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER)
                    .padding(bottom = 12.dp)
                    .height(6.dp)
                    .clip(CircleShape)
                    .background(track),
            ) {
                Box(Modifier.fillMaxWidth(barBp.coerceIn(0, 10_000) / 10_000f).fillMaxHeight().background(accent.fill))
            }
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
    ink: Color = Surface.meta,
) {
    val plain = parts.flatMap { it.split(" · ") }.filter { it.isNotEmpty() }
    val marked = accented.filter { it.isNotEmpty() }
    val accent = appAccent().text
    val soft = ink
    val largest = rememberLargestText()
    var stacked by remember(plain, marked, largest) { mutableStateOf(false) }
    val tokens = buildList {
        plain.forEachIndexed { index, part ->
            if (index > 0) add(MetaToken(" · ", soft))
            add(MetaToken(part, soft))
        }
        marked.forEach { part ->
            if (isNotEmpty()) add(MetaToken(" · ", soft))
            add(MetaToken(part, accent))
        }
    }
    var broken by remember(tokens) { mutableStateOf(emptySet<Int>()) }
    var width by remember(tokens) { mutableStateOf(0) }
    val style = kitTextStyle(KitType.Meta)
    if (!stacked) {
        val joined = buildAnnotatedString {
            tokens.forEachIndexed { index, token ->
                withStyle(SpanStyle(color = token.color)) { append(if (index in broken) "\n" else token.text) }
            }
        }
        Text(
            joined,
            style = style,
            maxLines = if (largest) 1 else lines,
            softWrap = !largest,
            overflow = if (largest) TextOverflow.Clip else TextOverflow.Ellipsis,
            onTextLayout = { layout ->
                if (largest) {
                    if (layout.hasVisualOverflow) stacked = true
                } else {
                    val shown = joined.text
                    val starts = IntArray(tokens.size)
                    var offset = 0
                    tokens.forEachIndexed { index, token ->
                        starts[index] = offset
                        offset += if (index in broken) 1 else token.text.length
                    }
                    val found = mutableSetOf<Int>()
                    for (line in 0 until layout.lineCount - 1) {
                        var end = layout.getLineEnd(line)
                        while (end > 0 && shown[end - 1] == ' ') end--
                        if (end >= 2 && shown[end - 1] == '·') {
                            val token = starts.indexOf(end - 2)
                            if (token >= 0 && tokens[token].text == " · ") found += token
                        }
                    }
                    if (layout.size.width != width) {
                        width = layout.size.width
                        broken = found
                    } else if (!broken.containsAll(found)) {
                        broken = broken + found
                    }
                }
            },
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

private data class MetaToken(val text: String, val color: Color)

@Composable
public fun StatusChipView(chip: RoomChip, modifier: Modifier = Modifier, onTap: ((String) -> Unit)? = null) {
    if (chip.icon.isEmpty() || chip.label.isEmpty()) {
        StatusChipText(chip, modifier, onTap)
        return
    }
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        CentraidIcon(chip.icon, tint = Surface.meta, size = 14.dp)
        StatusChipText(chip, Modifier, onTap)
    }
}

@Composable
private fun StatusChipText(chip: RoomChip, modifier: Modifier, onTap: ((String) -> Unit)?) {
    if (chip.label.isEmpty()) return
    val key = chip.selector_id.takeIf(String::isNotEmpty)
    val tagged = if (key != null && onTap != null) {
        modifier.clickable(role = Role.Button) { onTap(key) }.testTag(key)
    } else {
        modifier.testTag("kit-chip")
    }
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
    RoomTone.ROOM_TONE_ACCENT -> appAccent().text
    RoomTone.ROOM_TONE_ALERT -> StateColor.Red.text
    else -> if (neutral == "text") Surface.ink else Surface.meta
}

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

@Composable
internal fun listColor(key: String): Color? {
    val shared = when (key.lowercase()) {
        "blue" -> R.color.centraid_list_blue
        "graphite" -> R.color.centraid_list_graphite
        "indigo" -> R.color.centraid_list_indigo
        "mustard" -> R.color.centraid_list_mustard
        "orchid" -> R.color.centraid_list_orchid
        "petrol" -> R.color.centraid_list_petrol
        "raspberry" -> R.color.centraid_list_raspberry
        "violet" -> R.color.centraid_list_violet
        else -> return null
    }
    return centraidResource(shared)
}

@Composable
public fun hueColor(key: String, initials: Boolean = false): Color {
    StateColor.entries.firstOrNull { key == "state.${it.name.lowercase()}" }?.let { return it.fill }
    if (!initials || key !in PARTY_HUES) listColor(key.removePrefix("app."))?.let { return it }
    if (key == "red") return StateColor.Red.text
    if (key == "green") return StateColor.Green.text
    val app = key.removePrefix("app.")
    if (app in APP_HUES) return appAccent(app).text
    val role = when {
        key in PARTY_ROLES -> key
        key in PARTY_HUES -> "c" + key.replaceFirstChar { it.uppercase() }
        else -> "cSlate"
    }
    return centraidColor(role)
}

private val APP_HUES: Set<String> =
    setOf("calendar", "docs", "health", "locker", "money", "notes", "people", "photos", "reminders")

/** The eight party hues (`IDENTITY_HUE_KEYS` in `crates/design`). */
private val PARTY_HUES: Set<String> =
    setOf("rose", "amber", "ochre", "forest", "teal", "slate", "indigo", "violet")

/** The same eight, as the theme's colour roles. */
private val PARTY_ROLES: Set<String> = PARTY_HUES.mapTo(mutableSetOf()) { "c" + it.replaceFirstChar(Char::uppercaseChar) }
