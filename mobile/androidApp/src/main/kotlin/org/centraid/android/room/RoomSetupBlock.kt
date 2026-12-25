package org.centraid.android.room

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomSetup
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle

/**
 * HOME'S DAY-ONE CARD (`FirstHome`, `AndroidFirstHome`): the next step and how many are done, drawn
 * only while day one lasts. Rust states every word; a tap opens the "Finish setting up" sheet.
 */
@Composable
internal fun RoomSetupBlock(setup: RoomSetup, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .kitCard()
            .clickable(role = Role.Button) { onTap(setup.selector_id) }
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 14.dp)
            .testTag("block-setup"),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(setup.title, style = kitTextStyle(KitType.SheetTitle), color = Surface.ink)
            Text(setup.body, style = kitTextStyle(KitType.Meta), color = Surface.body)
            Text(setup.progress, style = kitTextStyle(KitType.Meta), color = Surface.meta)
        }
        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 18.dp)
    }
}
