package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomBanner
import centraid.core.v1.RoomTone
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitLink
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.hueColor
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.android.theme.centraidColor

/**
 * The band on a page's head: violet on an earlier version, amber (with its glyph) on a warning, and a
 * plain card with one sentence and its key when the phone keeps something from the page.
 */
@Composable
internal fun RoomBannerBlock(banner: RoomBanner, modifier: Modifier = Modifier, onTap: (String) -> Unit) {
    if (banner.tone == RoomTone.ROOM_TONE_NEUTRAL) {
        RoomLine(banner, modifier, onTap)
        return
    }
    val warning = banner.tone == RoomTone.ROOM_TONE_WARNING
    val ink = centraidColor(if (warning) "textDeepAmber" else "textDeepViolet")
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = if (LocalBlockInSection.current) 0.dp else KitGeometry.GUTTER, vertical = 6.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(if (warning) StateColor.Amber.tint else hueColor("violet").copy(alpha = 0.14f))
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 12.dp)
            .testTag("block-banner"),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (warning && banner.icon.isNotEmpty()) {
            CentraidIcon(banner.icon, tint = StateColor.Amber.fill, size = 18.dp, modifier = Modifier.padding(top = 2.dp))
        }
        Column(Modifier.weight(1f)) {
            if (warning) {
                KitText(banner.title, KitType.Row, ink, Modifier.semantics { heading() })
            } else {
                Text(
                    banner.title,
                    style = kitTextStyle(KitType.Key),
                    color = ink,
                    modifier = Modifier.semantics { heading() },
                )
            }
            if (banner.body.isNotEmpty()) KitText(banner.body, KitType.Meta, Surface.meta, Modifier.padding(top = 3.dp))
        }
    }
}

@Composable
private fun RoomLine(banner: RoomBanner, modifier: Modifier, onTap: (String) -> Unit) {
    val card = modifier
        .fillMaxWidth()
        .padding(horizontal = if (LocalBlockInSection.current) 0.dp else KitGeometry.GUTTER, vertical = 6.dp)
        .clip(RoundedCornerShape(16.dp))
        .background(Surface.card)
        .padding(start = KitGeometry.CARD_INSET, end = 10.dp, top = 4.dp, bottom = 4.dp)
        .testTag("block-banner")
    val sentence = @Composable { weight: Modifier ->
        KitText(banner.title, KitType.Meta, Surface.ink, weight.padding(vertical = 8.dp))
    }
    val key = @Composable { action: Modifier ->
        banner.action?.let { KitLink(it.label, { onTap(it.selector_id) }, action.testTag(it.selector_id)) }
    }
    if (rememberLargestText()) {
        Column(card) {
            sentence(Modifier)
            key(Modifier.offset(x = (-8).dp))
        }
    } else {
        Row(card, verticalAlignment = Alignment.CenterVertically) {
            sentence(Modifier.weight(1f))
            key(Modifier)
        }
    }
}
