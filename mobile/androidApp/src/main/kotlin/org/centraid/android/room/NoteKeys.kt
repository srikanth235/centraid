package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.shape.RoundedCornerShape
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_ALIGN_CENTER
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_ALIGN_END
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_ALIGN_START
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_BOLD
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_BULLETS
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_CHECKLIST
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_HEADING
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_HIGHLIGHT
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_INDENT
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_ITALIC
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_LINK
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_NUMBERS
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_OUTDENT
import centraid.core.v1.RoomNoteFormat.ROOM_NOTE_FORMAT_STRIKE
import centraid.core.v1.RoomNoteKey
import centraid.core.v1.RoomNoteKeys
import centraid.core.v1.RoomNotePartKind
import centraid.core.v1.RoomNotePlace
import centraid.core.v1.RoomRichAlign
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KIT_MENU_ROW
import org.centraid.android.kit.KitMenu
import org.centraid.android.kit.KitMenuAction
import org.centraid.android.kit.KitMenuCheck
import org.centraid.android.kit.KitMenuDivider
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.theme.centraidColor

private val LINE_MARK = Regex("^( *)(#{1,3} |[-*+] \\[[ xX]](?: |$)|[-*+] |[0-9]{1,9}\\. )?")

/** One line of the words, and what its mark makes of it. */
private class NoteLine(text: String, val start: Int, val end: Int) {
    private val found = LINE_MARK.find(text.substring(start, end))
    private val sign = found?.groupValues?.get(2).orEmpty()
    val indent = found?.groupValues?.get(1)?.length ?: 0
    val mark = (start + indent).let { it until it + sign.length }
    val format: RoomNoteFormat? = when {
        sign.isEmpty() -> null
        sign.startsWith("#") -> ROOM_NOTE_FORMAT_HEADING
        "[" in sign -> ROOM_NOTE_FORMAT_CHECKLIST
        sign[0].isDigit() -> ROOM_NOTE_FORMAT_NUMBERS
        else -> ROOM_NOTE_FORMAT_BULLETS
    }
    val isItem: Boolean get() = format != null && format != ROOM_NOTE_FORMAT_HEADING
}

private fun lineAt(text: String, at: Int): NoteLine {
    val start = text.lastIndexOf('\n', at - 1) + 1
    return NoteLine(text, start, text.indexOf('\n', at).let { if (it < 0) text.length else it })
}

private fun linesOf(text: String, selection: TextRange): List<NoteLine> = buildList {
    var at = selection.min
    do {
        add(lineAt(text, at))
        at = last().end + 1
    } while (at < selection.max)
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
    val line = NoteLine(text, start, at)
    val sign = text.substring(line.mark)
    val next = when (line.format) {
        ROOM_NOTE_FORMAT_CHECKLIST -> sign.take(2) + "[ ] "
        ROOM_NOTE_FORMAT_BULLETS -> sign
        ROOM_NOTE_FORMAT_NUMBERS -> (sign.dropLast(2).toInt() + 1).toString() + ". "
        else -> return typed
    }
    val end = text.indexOf('\n', at).let { if (it < 0) text.length else it }
    if (text.substring(line.mark.last + 1, end).isBlank()) {
        return TextFieldValue(text.removeRange(start, at), TextRange(start))
    }
    val prefix = text.substring(start, line.mark.first) + next
    return TextFieldValue(typed.text.replaceRange(caret, caret, prefix), TextRange(caret + prefix.length))
}

/** What the caret or the whole selection stands in: the keys of its place, those already in force, and those that would do nothing. */
internal class NoteStanding(page: NotePage, spot: NoteSpot, selection: TextRange) {
    private val kind = page.kind(spot)
    private val words = page.words(spot)
    private val lines = linesOf(words, selection)

    val place: RoomNotePlace = when (kind) {
        RoomNotePartKind.ROOM_NOTE_PART_KIND_TABLE -> RoomNotePlace.ROOM_NOTE_PLACE_TABLE
        RoomNotePartKind.ROOM_NOTE_PART_KIND_CODE -> RoomNotePlace.ROOM_NOTE_PLACE_CODE
        else -> if (lines[0].isItem) RoomNotePlace.ROOM_NOTE_PLACE_LIST else RoomNotePlace.ROOM_NOTE_PLACE_TEXT
    }

    val inForce: Set<RoomNoteFormat> = if (place == RoomNotePlace.ROOM_NOTE_PLACE_CODE) emptySet() else buildSet {
        val tokens = NoteInlineReader.tokens(words)
        val pieces = if (selection.collapsed) listOf(selection) else lines.mapNotNull { line ->
            val from = maxOf(line.start, selection.min)
            val piece = words.substring(from, maxOf(from, minOf(line.end, selection.max)))
            if (piece.isBlank()) null
            else TextRange(from + piece.length - piece.trimStart().length, from + piece.trimEnd().length)
        }
        MARKS.forEach { (format, marks) ->
            val held = pieces.all { piece -> tokens.any { it.mark in marks && it.holds(piece.min, piece.max) } }
            if (held && pieces.isNotEmpty()) add(format)
        }
        if (place == RoomNotePlace.ROOM_NOTE_PLACE_TABLE) {
            add(
                when (page.parts[spot.part].table?.aligns?.getOrNull(spot.column)) {
                    RoomRichAlign.ROOM_RICH_ALIGN_CENTER -> ROOM_NOTE_FORMAT_ALIGN_CENTER
                    RoomRichAlign.ROOM_RICH_ALIGN_END -> ROOM_NOTE_FORMAT_ALIGN_END
                    else -> ROOM_NOTE_FORMAT_ALIGN_START
                },
            )
        } else {
            lines.map { it.format }.distinct().singleOrNull()?.let(::add)
        }
    }

    val idle: Set<RoomNoteFormat> = buildSet {
        val code = place == RoomNotePlace.ROOM_NOTE_PLACE_CODE
        if (lines.none { if (code) it.indent > 0 else it.isItem && it.indent > 1 }) add(ROOM_NOTE_FORMAT_OUTDENT)
        val above = lines[0].start.let { if (it > 0) listOf(lineAt(words, it - 1)) else emptyList() }
        val deeper = (above + lines).zipWithNext().any { (upper, line) -> line.isItem && upper.isItem && line.indent / 2 <= upper.indent / 2 }
        if (!code && !deeper) add(ROOM_NOTE_FORMAT_INDENT)
    }

    private companion object {
        val MARKS = mapOf(
            ROOM_NOTE_FORMAT_BOLD to setOf(NoteMark.BOLD),
            ROOM_NOTE_FORMAT_ITALIC to setOf(NoteMark.ITALIC),
            ROOM_NOTE_FORMAT_STRIKE to setOf(NoteMark.STRIKE),
            ROOM_NOTE_FORMAT_HIGHLIGHT to setOf(NoteMark.HIGHLIGHT),
            ROOM_NOTE_FORMAT_LINK to setOf(NoteMark.LINK, NoteMark.ADDRESS),
        )
    }
}

/** The keys above the keyboard for where the caret stands, each with its own menu, as the core names them. */
@Composable
internal fun NoteToolbar(
    keys: List<RoomNoteKeys>,
    standing: NoteStanding,
    tag: String,
    modifier: Modifier = Modifier,
    onFormat: (RoomNoteFormat) -> Unit,
) {
    val shown = keys.firstOrNull { it.place == standing.place }?.keys.orEmpty()
    KeyboardToolbar(shown, "$tag-hide-keyboard", modifier.testTag("$tag-toolbar")) { key ->
        val action = key.action ?: return@KeyboardToolbar
        val acts = action.enabled && key.format !in standing.idle
        var open by remember(action.selector_id) { mutableStateOf(false) }
        Box {
            val press = { if (key.menu.isEmpty()) onFormat(key.format) else open = true }
            if (action.icon.isEmpty()) {
                WordKey(action, acts, press)
            } else {
                KeyboardKey(
                    action.icon, action.label, action.selector_id, enabled = acts,
                    selected = key.format in standing.inForce,
                    glyph = if (action.icon == "TextStyle") ({ KitText("Aa", KitType.Key, Surface.ink, maxLines = 1) }) else null,
                    onPress = press,
                )
            }
            KitMenu(expanded = open, onDismissRequest = { open = false }, overKeyboard = true) {
                NoteKeyMenu(key.menu, standing) {
                    open = false
                    onFormat(it)
                }
            }
        }
    }
}

@Composable
private fun WordKey(action: RoomAction, enabled: Boolean, onPress: () -> Unit) {
    Row(
        Modifier
            .height(48.dp)
            .clip(RoundedCornerShape(8.dp))
            .clickable(enabled = enabled, role = Role.DropdownList, onClick = onPress)
            .testTag(action.selector_id)
            .padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val ink = if (enabled) Surface.ink else centraidColor("textDisabled")
        KitText(action.label, KitType.Key, ink, maxLines = 1)
        CentraidIcon("ChevronDown", tint = ink, size = 16.dp)
    }
}

@Composable
private fun NoteKeyMenu(menu: List<RoomNoteKey>, standing: NoteStanding, onFormat: (RoomNoteFormat) -> Unit) {
    val icons = menu.filter { it.in_row }
    if (icons.isNotEmpty()) {
        Row(Modifier.fillMaxWidth().heightIn(min = KIT_MENU_ROW)) {
            icons.forEachIndexed { index, key ->
                if (index > 0) Spacer(Modifier.width(1.dp).height(48.dp).background(Surface.line))
                MarkKey(key, key.format in standing.inForce, Modifier.weight(1f)) { onFormat(key.format) }
            }
        }
        KitMenuDivider()
    }
    val rows = menu.filter { !it.in_row }
    val ticks = rows.any { it.format in standing.inForce }
    rows.forEach { key ->
        val action = key.action ?: return@forEach
        val on = key.format in standing.inForce
        if (key.divided) KitMenuDivider()
        KitMenuAction(
            label = action.label,
            icon = action.icon,
            onClick = { onFormat(key.format) },
            destructive = action.destructive,
            enabled = action.enabled && key.format !in standing.idle,
            trailing = if (ticks) ({ KitMenuCheck(on) }) else null,
            modifier = Modifier.testTag(action.selector_id).semantics { selected = on },
        )
    }
}

@Composable
private fun MarkKey(key: RoomNoteKey, on: Boolean, modifier: Modifier, onPress: () -> Unit) {
    val action = key.action ?: return
    val ink = Surface.ink
    Box(
        modifier
            .height(48.dp)
            .then(if (on) Modifier.background(Surface.fill) else Modifier)
            .drawBehind { if (on) drawRect(ink, Offset(0f, size.height - 2.dp.toPx()), Size(size.width, 2.dp.toPx())) }
            .clickable(enabled = action.enabled, role = Role.Checkbox, onClick = onPress)
            .alpha(if (action.enabled) 1f else 0.4f)
            .testTag(action.selector_id)
            .semantics {
                contentDescription = action.label
                toggleableState = ToggleableState(on)
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(action.icon, tint = ink, size = 20.dp)
    }
}
