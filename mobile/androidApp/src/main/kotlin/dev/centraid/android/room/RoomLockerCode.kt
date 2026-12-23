package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomLockerCode
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitWords
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import kotlinx.coroutines.delay

/**
 * LOCKER'S ONE-TIME CODE (`PartLockerCode.dc.html`): a ring with the seconds remaining, the code in
 * mono, and a green Copy pill. The room plane has no clock, so this counts down from when the
 * block arrived and asks Rust for the next code at zero.
 */
@Composable
internal fun RoomLockerCodeBlock(
    code: RoomLockerCode,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var remaining by remember(code) { mutableIntStateOf(code.seconds_left) }
    LaunchedEffect(code) {
        while (remaining > 0) {
            delay(1_000)
            remaining -= 1
        }
        onTap(code.refresh_selector_id)
    }
    val period = code.period_seconds.coerceAtLeast(1)
    Row(
        modifier
            .padding(horizontal = KitGeometry.GUTTER)
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(36.dp).clearAndSetSemantics { }, contentAlignment = Alignment.Center) {
            CircularProgressIndicator(
                progress = { remaining.toFloat() / period },
                modifier = Modifier.size(36.dp),
                color = StateColor.Green.text,
                trackColor = StateColor.Green.tint,
                strokeWidth = 3.dp,
            )
            Text("$remaining", color = StateColor.Green.text, fontSize = 11.sp, fontWeight = FontWeight.Bold)
        }
        Column(
            Modifier
                .weight(1f)
                .clearAndSetSemantics { contentDescription = code.a11y_label },
        ) {
            Text(code.label, color = Surface.meta, fontSize = 12.sp)
            Text(
                code.code,
                color = Surface.ink,
                fontSize = 26.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
                letterSpacing = 2.sp,
                maxLines = 1,
            )
        }
        val copy = KitWords.copy(code.label)
        Box(
            Modifier
                .size(48.dp)
                .clip(CircleShape)
                .clickable(role = Role.Button) { onTap(code.copy_selector_id) }
                .testTag(code.copy_selector_id)
                .semantics { contentDescription = copy },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier.size(36.dp).background(StateColor.Green.tint, CircleShape),
                contentAlignment = Alignment.Center,
            ) { CentraidIcon(iconKey = "Copy", tint = StateColor.Green.text, size = 18.dp) }
        }
    }
}
