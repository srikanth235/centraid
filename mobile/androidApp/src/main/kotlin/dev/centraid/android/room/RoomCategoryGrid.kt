package dev.centraid.android.room

import androidx.compose.foundation.background
import dev.centraid.android.kit.Surface
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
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
import centraid.core.v1.RoomCategoryTile
import centraid.core.v1.RoomCategoryGrid
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.rememberLargestText

/** A grid of category tiles (`PartCategoryGrid.dc.html`): white card tiles two to a row, then the optional bar. */
@Composable
internal fun RoomCategoryGridBlock(
    smart: RoomCategoryGrid,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val perRow = if (rememberLargestText()) 1 else 2
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp)
            .testTag("category-grid"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        smart.tiles.chunked(perRow).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { list ->
                    CardTile(list, onTap, Modifier.weight(1f))
                }
                repeat(perRow - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
        smart.bar?.let { CompletedBar(it, onTap) }
    }
}

@Composable
private fun smartFill(list: RoomCategoryTile): Color =
    resolveCanvasHueColor(list.glyph?.hue_key.orEmpty(), appAccent("reminders").fill)

private fun Modifier.smartTarget(list: RoomCategoryTile, onTap: (String) -> Unit): Modifier =
    this
        .clickable { onTap(list.selector_id) }
        .testTag(list.selector_id.ifEmpty { "category-tile" })
        .clearAndSetSemantics {
            contentDescription = list.a11y_label.ifEmpty { list.label }
            role = Role.Button
        }

@Composable
private fun CardTile(list: RoomCategoryTile, onTap: (String) -> Unit, modifier: Modifier) {
    if (rememberLargestText()) {
        Row(
            modifier
                .heightIn(min = 52.dp)
                .clip(RoundedCornerShape(16.dp))
                .background(Surface.card)
                .smartTarget(list, onTap)
                .padding(12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(Modifier.size(30.dp).clip(CircleShape).background(smartFill(list)), contentAlignment = Alignment.Center) {
                CentraidIcon(list.glyph?.icon.orEmpty(), tint = Color.White, size = 15.dp)
            }
            KitText(list.label, KitType.Row, Surface.ink, Modifier.weight(1f))
            KitText(list.count_label, KitType.Row, Surface.ink, maxLines = 1)
        }
        return
    }
    Column(
        modifier
            .heightIn(min = 76.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .smartTarget(list, onTap)
            .padding(12.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
            Box(
                Modifier.size(30.dp).clip(CircleShape).background(smartFill(list)),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(list.glyph?.icon.orEmpty(), tint = Color.White, size = 15.dp)
            }
            Spacer(Modifier.weight(1f))
            Text(list.count_label, color = Surface.ink, fontSize = 22.sp, fontWeight = FontWeight.Bold, maxLines = 1)
        }
        Text(list.label, color = Surface.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}

@Composable
private fun CompletedBar(list: RoomCategoryTile, onTap: (String) -> Unit) {
    val stacked = rememberLargestText()
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = if (stacked) 52.dp else 64.dp)
            .clip(RoundedCornerShape(28.dp))
            .background(smartFill(list))
            .smartTarget(list, onTap)
            .padding(horizontal = 18.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        CentraidIcon(list.glyph?.icon.orEmpty(), tint = Color.White, size = 22.dp)
        KitText(list.label, if (stacked) KitType.Row else KitType.Section, Color.White, Modifier.weight(1f))
        if (!stacked) KitText(list.trailing, KitType.Meta, Color.White.copy(alpha = 0.85f), maxLines = 1)
    }
}
