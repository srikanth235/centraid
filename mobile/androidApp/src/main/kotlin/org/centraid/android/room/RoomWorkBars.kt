package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActionBar
import centraid.core.v1.RoomBarKey
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomField
import centraid.core.v1.RoomFloatBar
import org.centraid.android.kit.BandPolicy
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.bandFloor
import org.centraid.android.kit.bandGround
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.theme.centraidType

private const val OFF_ALPHA = 0.4f

/** 0xRRGGBB on white paper, which a dark phone does not turn. */
internal fun paperColor(rgb: Int): Color = Color(0xFF000000.toInt() or rgb)

/** The tools of a page being worked on: words under each glyph, and the chosen tool on a plate. */
@Composable
internal fun RoomToolBarSlot(bar: RoomActionBar, onTap: (String) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp)
            .bandFloor()
            .bandGround(RoundedCornerShape(28.dp))
            .padding(6.dp)
            .testTag("room-tool-bar"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        bar.keys.forEach { ToolKey(it, onTap) }
    }
}

@Composable
private fun RowScope.ToolKey(key: RoomBarKey, onTap: (String) -> Unit) {
    val tint = if (key.destructive && !key.disabled) StateColor.Red.text else Surface.ink
    Column(
        Modifier
            .weight(1f)
            .alpha(if (key.disabled) OFF_ALPHA else 1f)
            .heightIn(min = 48.dp)
            .clip(RoundedCornerShape(22.dp))
            .then(if (key.on) Modifier.background(Surface.fill) else Modifier)
            .selectable(selected = key.on, enabled = !key.disabled, role = Role.Button) { onTap(key.selector_id) }
            .padding(vertical = 4.dp)
            .testTag(key.selector_id),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        CentraidIcon(key.icon, tint = tint, size = BandPolicy.BAND_ICON_SIZE.dp)
        Text(
            key.label,
            style = centraidType("band", scales = false),
            fontWeight = if (key.on) FontWeight.SemiBold else null,
            color = tint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(top = BandPolicy.BAND_LABEL_GAP.dp),
        )
    }
}

/** The round bar over a page being worked on: the words to find, a pen's colours, or what a drag does as keys. */
@Composable
internal fun RoomFloatBarSlot(bar: RoomFloatBar, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    val spreads = bar.field_ == null && bar.keys.isEmpty() && bar.label.isNotEmpty() && bar.colours == null
    Box(
        Modifier.fillMaxWidth().padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 4.dp),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            Modifier
                .then(if (spreads || bar.field_ != null) Modifier.fillMaxWidth() else Modifier)
                .bandGround(CircleShape)
                .heightIn(min = if (bar.field_ != null) 56.dp else 48.dp)
                .padding(horizontal = 8.dp)
                .testTag("room-float-bar"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val key = if (bar.before.size + bar.keys.size > 6) 44.dp else 48.dp
            bar.before.forEach { FloatKey(it, key, onTap) }
            bar.field_?.let { FindField(it, onChange, onTap, Modifier.weight(1f)) }
            bar.colours?.let { Colours(it, onChange) }
            if (bar.colours != null && bar.keys.isNotEmpty()) {
                Spacer(Modifier.padding(horizontal = 4.dp).width(1.dp).height(24.dp).background(Surface.border))
            }
            if (spreads) Spacer(Modifier.weight(1f))
            if (bar.label.isNotEmpty()) {
                KitText(bar.label, KitType.Meta, Surface.body, Modifier.padding(horizontal = 8.dp).testTag("float-bar-label"), maxLines = 1)
            }
            bar.keys.forEach { FloatKey(it, key, onTap) }
        }
    }
}

@Composable
private fun FloatKey(action: RoomAction, width: Dp, onTap: (String) -> Unit) {
    Box(
        Modifier
            .size(width, 48.dp)
            .alpha(if (action.enabled) 1f else OFF_ALPHA)
            .clip(CircleShape)
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .semantics { contentDescription = action.label }
            .testTag(action.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(action.icon, tint = if (action.destructive) StateColor.Red.text else Surface.ink, size = 20.dp)
    }
}

@Composable
private fun Colours(choice: RoomChoice, onChange: (RoomChange) -> Unit) {
    var seq by remember(choice.selector_id) { mutableStateOf(0L) }
    choice.options.forEach { option ->
        Box(
            Modifier
                .size(48.dp)
                .clip(CircleShape)
                .selectable(selected = option.selected, role = Role.RadioButton) {
                    seq += 1
                    onChange(RoomChange(selector_id = choice.selector_id, seq = seq, option = option.id))
                }
                .semantics { contentDescription = option.label }
                .testTag("${choice.selector_id}-${option.id}"),
            contentAlignment = Alignment.Center,
        ) {
            if (option.selected) Spacer(Modifier.size(36.dp).border(2.dp, Surface.ink, CircleShape))
            Spacer(Modifier.size(26.dp).background(paperColor(option.rgb), CircleShape))
        }
    }
}

@Composable
private fun FindField(field: RoomField, onChange: (RoomChange) -> Unit, onTap: (String) -> Unit, modifier: Modifier) {
    val text = field.text ?: return
    val state = rememberRoomText(field.selector_id, text.value_, text.accepted_seq, onChange)
    var input by remember(field.selector_id) { mutableStateOf(TextFieldValue(state.value, TextRange(state.value.length))) }
    if (input.text != state.value) input = TextFieldValue(state.value, TextRange(state.value.length))
    val focus = remember { FocusRequester() }
    LaunchedEffect(field.selector_id) { if (field.focused) runCatching { focus.requestFocus() } }
    Row(modifier.padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        CentraidIcon("Search", tint = Surface.meta, size = BandPolicy.SEARCH_GLYPH.dp)
        Box(Modifier.weight(1f).padding(horizontal = 8.dp)) {
            if (state.value.isEmpty()) KitText(field.hint, KitType.Row, Surface.meta, maxLines = 1)
            BasicTextField(
                value = input,
                onValueChange = { next ->
                    input = next
                    state.onEdit(next.text)?.let { (words, seq) ->
                        onChange(RoomChange(selector_id = field.selector_id, seq = seq, text = words))
                    }
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    imeAction = ImeAction.Search,
                ),
                keyboardActions = KeyboardActions(onSearch = { if (text.submit_selector_id.isNotEmpty()) onTap(text.submit_selector_id) }),
                textStyle = kitTextStyle(KitType.Row).copy(color = Surface.ink),
                cursorBrush = SolidColor(Surface.ink),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusRequester(focus)
                    .semantics { contentDescription = field.label }
                    .testTag(field.selector_id),
            )
        }
    }
}
