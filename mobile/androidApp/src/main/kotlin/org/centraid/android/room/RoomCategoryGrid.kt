package org.centraid.android.room

import androidx.compose.foundation.background
import org.centraid.android.kit.Surface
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
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomCategoryTile
import centraid.core.v1.RoomCategoryGrid
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberLargestText

/**
 * A grid of category tiles (`PartCategoryGrid.dc.html`): white card tiles two to a row, or for choices
 * an app's mark over one word, four to a row.
 */
@Composable
internal fun RoomCategoryGridBlock(
    smart: RoomCategoryGrid,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val largest = rememberLargestText()
    if (smart.choices && largest) {
        Column(
            modifier
                .fillMaxWidth()
                .padding(horizontal = KitGeometry.GUTTER)
                .kitCard()
                .testTag("category-grid"),
        ) {
            smart.tiles.forEachIndexed { index, list ->
                RowTile(list, Modifier.smartTarget(list, onTap).padding(horizontal = 14.dp, vertical = 10.dp))
                if (index < smart.tiles.lastIndex) RoomHairline(startIndent = 14.dp)
            }
        }
        return
    }
    val perRow = if (smart.choices) 4 else if (largest) 1 else 2
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = if (smart.choices) 0.dp else 4.dp)
            .testTag("category-grid"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        smart.tiles.chunked(perRow).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { list ->
                    val tile = Modifier.weight(1f).kitCard().smartTarget(list, onTap)
                    when {
                        smart.choices -> ChoiceTile(list, tile)
                        largest -> RowTile(list, tile.padding(12.dp))
                        else -> CardTile(list, tile)
                    }
                }
                repeat(perRow - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

private fun Modifier.smartTarget(list: RoomCategoryTile, onTap: (String) -> Unit): Modifier =
    this
        .clickable { onTap(list.selector_id) }
        .testTag(list.selector_id.ifEmpty { "category-tile" })
        .clearAndSetSemantics {
            contentDescription = list.a11y_label.ifEmpty { list.label }
            role = Role.Button
        }

@Composable
private fun TileMark(list: RoomCategoryTile, side: Dp = 30.dp) {
    Box(
        Modifier.size(side).clip(RoundedCornerShape(side * 0.28f))
            .background(resolveCanvasHueColor(list.glyph?.hue_key.orEmpty(), appAccent("reminders").fill)),
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(list.glyph?.icon.orEmpty(), tint = Color.White, size = side / 2)
    }
}

@Composable
private fun ChoiceTile(list: RoomCategoryTile, modifier: Modifier) {
    Column(
        modifier.heightIn(min = 72.dp).padding(horizontal = 2.dp, vertical = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
    ) {
        TileMark(list)
        BasicText(
            list.label,
            style = kitTextStyle(KitType.Meta).copy(color = Surface.ink),
            maxLines = 1,
            autoSize = TextAutoSize.StepBased(minFontSize = 10.sp, maxFontSize = kitTextStyle(KitType.Meta).fontSize),
        )
    }
}

@Composable
private fun RowTile(list: RoomCategoryTile, modifier: Modifier) {
    Row(
        modifier.fillMaxWidth().heightIn(min = 52.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TileMark(list, 40.dp)
        BasicText(
            list.label,
            Modifier.weight(1f),
            style = kitTextStyle(KitType.Row).copy(color = Surface.ink),
            maxLines = 1,
            autoSize = TextAutoSize.StepBased(minFontSize = 10.sp, maxFontSize = kitTextStyle(KitType.Row).fontSize),
        )
        if (list.count_label.isNotEmpty()) KitText(list.count_label, KitType.Row, Surface.ink, maxLines = 1)
    }
}

@Composable
private fun CardTile(list: RoomCategoryTile, modifier: Modifier) {
    Column(
        modifier.heightIn(min = 76.dp).padding(12.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
            TileMark(list)
            Spacer(Modifier.weight(1f))
            KitText(list.count_label, KitType.Hero, Surface.ink, maxLines = 1)
        }
        KitText(list.label, KitType.Action, Surface.ink, maxLines = 1)
    }
}
