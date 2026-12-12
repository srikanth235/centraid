package dev.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.rememberLargestText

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
    Box(
        modifier
            .size(CHAT_TARGET)
            .clip(CircleShape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .testTag(tag)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        if (fill != Color.Transparent) {
            Box(Modifier.size(40.dp).clip(CircleShape).background(fill), contentAlignment = Alignment.Center) {
                CentraidIcon(iconKey = icon, tint = tint, size = glyph)
            }
        } else {
            CentraidIcon(iconKey = icon, tint = tint, size = glyph)
        }
    }
}

/** Deterministic choices (Continue, Make it shorter, Load earlier messages) as outline pills. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ChatChips(choices: List<RoomAction>, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    if (choices.isEmpty()) return
    val chip: @Composable (RoomAction) -> Unit = { choice ->
        Text(
            choice.label,
            color = if (choice.enabled) Surface.ink else Surface.meta,
            fontSize = 14.sp,
            modifier = Modifier
                .heightIn(min = CHAT_TARGET)
                .wrapContentHeight(Alignment.CenterVertically)
                .clip(CircleShape)
                .border(1.dp, Surface.border, CircleShape)
                .clickable(enabled = choice.enabled, role = Role.Button) { onTap(choice.selector_id) }
                .testTag(choice.selector_id)
                .padding(horizontal = 14.dp, vertical = 8.dp),
        )
    }
    if (rememberLargestText()) {
        FlowRow(
            modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) { choices.forEach { chip(it) } }
    } else {
        Row(
            modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) { choices.forEach { chip(it) } }
    }
}

@Composable
internal fun ChatPill(action: RoomAction, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier
            .heightIn(min = CHAT_TARGET)
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .testTag(action.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            action.label,
            color = if (action.enabled) Surface.ink else Surface.meta,
            fontSize = 14.sp,
            fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
            modifier = Modifier
                .clip(CircleShape)
                .border(1.dp, Surface.border, CircleShape)
                .padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}
