package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.filledClickable
import org.centraid.android.kit.grown
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberInsetPress

internal val CHAT_TARGET: Dp = 48.dp

/** A bare glyph key with a 48 dp target; its label is what a screen reader says. */
@Composable
internal fun ChatGlyphKey(
    icon: String,
    label: String,
    tag: String,
    tint: Color,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    fill: Color = Color.Transparent,
    glyph: Dp = 20.dp,
    onClick: () -> Unit,
) {
    val press = rememberInsetPress()
    Box(
        modifier
            .size(CHAT_TARGET)
            .then(press.button(enabled, onClick = onClick))
            .testTag(tag)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(40.dp).then(press.face(filled = fill != Color.Transparent)).background(fill), contentAlignment = Alignment.Center) {
            CentraidIcon(iconKey = icon, tint = tint, size = glyph)
        }
    }
}

/** Read in the direction of its own words, at the side the layout starts from: "7 h 12" is never "h 12 7". */
@Composable
internal fun TextStyle.asWritten(): TextStyle = copy(
    textDirection = TextDirection.ContentOrLtr,
    textAlign = if (LocalLayoutDirection.current == LayoutDirection.Rtl) TextAlign.Right else TextAlign.Left,
)

@Composable
internal fun ChatText(text: String, rung: KitType, color: Color, modifier: Modifier = Modifier) {
    Text(text, style = kitTextStyle(rung).asWritten(), color = color, modifier = modifier)
}

/** Stands [height] tall among its neighbours and still takes a touch 48 dp tall. */
internal fun Modifier.slimTarget(height: Dp): Modifier = layout { measurable, constraints ->
    val spare = (CHAT_TARGET - height).roundToPx()
    val placeable = measurable.measure(constraints.copy(minHeight = CHAT_TARGET.roundToPx(), maxHeight = Constraints.Infinity))
    layout(placeable.width, placeable.height - spare) { placeable.place(0, -spare / 2) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ChatButtons(buttons: List<RoomAction>, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    FlowRow(
        modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) { buttons.forEach { ChatButton(it, onTap) } }
}

@Composable
private fun ChatButton(button: RoomAction, onTap: (String) -> Unit) {
    val shell = appAccent("")
    val ink = when {
        !button.enabled -> Surface.meta
        button.primary -> shell.onFill
        button.destructive -> StateColor.Red.text
        else -> Surface.ink
    }
    val icon: @Composable () -> Unit = { if (button.icon.isNotEmpty()) CentraidIcon(button.icon, tint = ink, size = (if (button.primary) 14.dp else 16.dp).grown()) }
    Row(
        Modifier
            .heightIn(min = CHAT_TARGET)
            .clip(CircleShape)
            .then(if (button.primary) Modifier.background(shell.fill) else Modifier.border(KitGeometry.HAIRLINE, Surface.border, CircleShape))
            .filledClickable(button.enabled, filled = button.primary, role = Role.Button) { onTap(button.selector_id) }
            .testTag(button.selector_id)
            .semantics { if (button.primary) selected = true }
            .padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (!button.primary) icon()
        ChatText(button.label, KitType.Action, ink, Modifier.weight(1f, fill = false))
        if (button.primary) icon()
    }
}

@Composable
internal fun ChatPill(action: RoomAction, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val press = rememberInsetPress()
    Box(
        modifier
            .heightIn(min = CHAT_TARGET)
            .then(press.button(action.enabled) { onTap(action.selector_id) })
            .testTag(action.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            action.label,
            color = if (action.enabled) Surface.ink else Surface.meta,
            fontSize = 14.sp,
            fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
            modifier = press.face()
                .border(1.dp, Surface.border, CircleShape)
                .padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}
