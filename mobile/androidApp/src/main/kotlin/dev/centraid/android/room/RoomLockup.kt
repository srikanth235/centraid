package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomLockup
import centraid.core.v1.RoomTone
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.hueColor
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidDark
import dev.centraid.android.theme.centraidType
import dev.centraid.design.CentraidGeometry

@Composable
internal fun RoomLockupView(
    name: String,
    lockup: RoomLockup,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val largest = rememberLargestText()
    Row(
        modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val hue = lockup.hue_key.takeIf { it.isNotEmpty() }?.let { hueColor(it) }
        val share = (if (centraidDark()) CentraidGeometry.ICON_CHIP_TINT_DARK else CentraidGeometry.ICON_CHIP_TINT_LIGHT).toFloat()
        Box(
            Modifier
                .size(40.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(hue?.copy(alpha = share) ?: Surface.card),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                lockup.initial,
                style = centraidType("smallStrong"),
                color = hue ?: Surface.ink,
            )
        }
        Column(Modifier.weight(1f)) {
            Text(
                name,
                style = centraidType("title").copy(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.Medium),
                color = Surface.ink,
                maxLines = if (largest) Int.MAX_VALUE else 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
            if (lockup.status.isNotEmpty()) {
                val loud = lockup.status_tone == RoomTone.ROOM_TONE_SEAM || lockup.status_tone == RoomTone.ROOM_TONE_WARNING
                val door = Modifier
                    .heightIn(min = 18.dp)
                    .then(
                        if (lockup.status_selector_id.isNotEmpty()) {
                            Modifier.clickable { onTap(lockup.status_selector_id) }
                        } else {
                            Modifier
                        },
                    )
                    .testTag(lockup.status_selector_id.ifEmpty { "home/status" })
                val state: @Composable () -> Unit = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Box(
                            Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(if (loud) StateColor.Amber.text else StateColor.Green.text),
                        )
                        Text(lockup.status, style = centraidType("mono"), color = if (loud) Surface.ink else Surface.meta)
                    }
                }
                val verb: @Composable () -> Unit = {
                    if (lockup.status_verb.isNotEmpty()) {
                        Text(lockup.status_verb, style = centraidType("mono"), color = centraidColor("link"), fontWeight = FontWeight.Medium)
                    }
                }
                if (largest) {
                    Column(door) {
                        state()
                        verb()
                    }
                } else {
                    Row(door, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        state()
                        if (lockup.status_verb.isNotEmpty()) {
                            Text("·", style = centraidType("mono"), color = Surface.meta)
                            verb()
                        }
                    }
                }
            }
        }
    }
}
