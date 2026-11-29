package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomRemindersSmartList
import centraid.core.v1.RoomRemindersSmartLists
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.rememberLargestText

/** Reminders' smart lists (`AndroidReminders.dc.html`): four list-coloured tiles two to a row, then Completed. */
@Composable
internal fun RoomRemindersSmartListsBlock(
    smart: RoomRemindersSmartLists,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val perRow = if (rememberLargestText()) 1 else 2
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp)
            .testTag("reminders-smart-lists"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        smart.lists.chunked(perRow).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { list -> SmartTile(list, onTap, Modifier.weight(1f)) }
                repeat(perRow - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
        smart.completed?.let { CompletedBar(it, onTap) }
    }
}

@Composable
private fun smartFill(list: RoomRemindersSmartList): Color =
    resolveCanvasHueColor(list.glyph?.hue_key.orEmpty(), appAccent("reminders").fill)

private fun Modifier.smartTarget(list: RoomRemindersSmartList, onTap: (String) -> Unit): Modifier =
    this
        .clickable { onTap(list.selector_id) }
        .testTag(list.selector_id.ifEmpty { "reminders-smart" })
        .clearAndSetSemantics {
            contentDescription = list.a11y_label.ifEmpty { list.label }
            role = Role.Button
        }

@Composable
private fun SmartTile(list: RoomRemindersSmartList, onTap: (String) -> Unit, modifier: Modifier) {
    Column(
        modifier
            .heightIn(min = 96.dp)
            .clip(RoundedCornerShape(28.dp))
            .background(smartFill(list))
            .smartTarget(list, onTap)
            .padding(16.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
            CentraidIcon(list.glyph?.icon.orEmpty(), tint = Color.White, size = 24.dp)
            Spacer(Modifier.weight(1f))
            Text(list.count_label, color = Color.White, fontSize = 28.sp, fontWeight = FontWeight.Bold, maxLines = 1)
        }
        KitText(list.label, KitType.Section, Color.White, maxLines = 1)
    }
}

@Composable
private fun CompletedBar(list: RoomRemindersSmartList, onTap: (String) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .clip(RoundedCornerShape(28.dp))
            .background(smartFill(list))
            .smartTarget(list, onTap)
            .padding(horizontal = 18.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CentraidIcon(list.glyph?.icon.orEmpty(), tint = Color.White, size = 22.dp)
        Spacer(Modifier.width(14.dp))
        KitText(list.label, KitType.Section, Color.White, Modifier.weight(1f), maxLines = 1)
        KitText(list.trailing, KitType.Meta, Color.White.copy(alpha = 0.85f), maxLines = 1)
    }
}
