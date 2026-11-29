package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomKey
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface

/** The header's leading chip ("‹ November" on Calendar's Day and Week), drawn in place of the title. */
@Composable
internal fun RoomLeadChip(key: RoomKey, onTap: (String) -> Unit) {
    val shape = RoundedCornerShape(percent = 50)
    Row(
        Modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(shape)
            .background(Surface.card)
            .border(KitGeometry.HAIRLINE, Surface.border, shape)
            .clickable(enabled = key.enabled) { onTap(key.selector_id) }
            .padding(horizontal = 14.dp)
            .testTag(key.selector_id.ifEmpty { "header-lead" })
            .clearAndSetSemantics {
                contentDescription = key.label
                role = Role.Button
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (key.icon.isNotEmpty()) CentraidIcon(key.icon, tint = Surface.ink, size = 16.dp)
        KitText(key.label, KitType.Section, Surface.ink, maxLines = 1)
    }
}
