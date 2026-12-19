package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomBanner
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.hueColor
import dev.centraid.android.kit.kitTextStyle

/** The violet band on an earlier version: the moment it shows, and that it is read only. */
@Composable
internal fun RoomBannerBlock(banner: RoomBanner, modifier: Modifier = Modifier) {
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = if (LocalBlockInSection.current) 0.dp else KitGeometry.GUTTER, vertical = 6.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(hueColor("violet").copy(alpha = 0.14f))
            .padding(horizontal = 14.dp, vertical = 12.dp),
    ) {
        Text(
            banner.title,
            style = kitTextStyle(KitType.Key),
            color = Surface.ink,
            modifier = Modifier.semantics { heading() },
        )
        if (banner.body.isNotEmpty()) KitText(banner.body, KitType.Meta, Surface.meta, Modifier.padding(top = 3.dp))
    }
}
