package dev.centraid.android.room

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
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.CourtyardMarkView
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.kitCard
import dev.centraid.android.kit.kitTextStyle

/**
 * HOME'S DAY-ONE CARD (`FirstHome`, `AndroidFirstHome`): the courtyard mark and the next step, drawn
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
            .padding(horizontal = 16.dp, vertical = 14.dp)
            .testTag("block-setup"),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CourtyardMarkView(setup.mark, size = 48.dp, fillIn = true)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(setup.title, style = kitTextStyle(KitType.SheetTitle), color = Surface.ink)
            Text(setup.body, style = kitTextStyle(KitType.Meta), color = Surface.body)
        }
        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 18.dp)
    }
}
