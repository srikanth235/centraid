package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatBanner
import centraid.core.v1.RoomChatPhase
import centraid.core.v1.RoomChatSetup
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent

internal fun setupShowsProgressActions(phase: RoomChatPhase): Boolean =
    phase == RoomChatPhase.ROOM_CHAT_PHASE_DOWNLOADING ||
        phase == RoomChatPhase.ROOM_CHAT_PHASE_PAUSED ||
        phase == RoomChatPhase.ROOM_CHAT_PHASE_WAITING_WIFI

/** How a setup card draws its keys: a choice of two sits side by side, one outlined key stands alone. */
internal enum class SetupKeys { STACKED, CHOICE, OUTLINED_ONLY }

internal fun setupKeys(phase: RoomChatPhase, actions: Int): SetupKeys = when {
    phase == RoomChatPhase.ROOM_CHAT_PHASE_ASK_MOBILE_DATA && actions == 2 -> SetupKeys.CHOICE
    phase == RoomChatPhase.ROOM_CHAT_PHASE_LOW_STORAGE -> SetupKeys.OUTLINED_ONLY
    else -> SetupKeys.STACKED
}

/** The model's lifecycle as a card over the disabled composer; the greeting stays above it. */
@Composable
internal fun ChatSetupCard(setup: RoomChatSetup, onTap: (String) -> Unit) {
    val progressive = setupShowsProgressActions(setup.phase)
    val keys = setupKeys(setup.phase, setup.actions.size)
    val roomy = LocalDensity.current.fontScale > 1.3f
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(22.dp))
            .background(Surface.card)
            .border(1.dp, Surface.border, RoundedCornerShape(22.dp))
            .padding(16.dp)
            .testTag("chat-setup"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_CHECKING) {
                CircularProgressIndicator(Modifier.size(16.dp), color = Surface.meta, strokeWidth = 2.dp)
            }
            if (setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_LOW_STORAGE) {
                CentraidIcon(iconKey = "AlertCircle", tint = StateColor.Amber.text, size = 20.dp)
            }
            Text(
                setup.title,
                color = Surface.ink,
                fontSize = 17.sp,
                lineHeight = 22.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.weight(1f),
            )
            if (setup.size_label.isNotEmpty()) Text(setup.size_label, color = Surface.meta, fontSize = 15.sp)
        }
        setup.progress?.let { progress ->
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Surface.line)) {
                    Box(
                        Modifier
                            .fillMaxWidth(progress.fraction_milli.coerceIn(0, 1000) / 1000f)
                            .fillMaxHeight()
                            .background(Surface.ink),
                    )
                }
                Row(Modifier.fillMaxWidth()) {
                    Text(progress.label, color = Surface.meta, fontSize = 13.sp, modifier = Modifier.weight(1f))
                    Text(progress.percent_label, color = Surface.meta, fontSize = 13.sp)
                }
            }
        }
        if (setup.body.isNotEmpty()) Text(setup.body, color = Surface.meta, fontSize = 15.sp, lineHeight = 21.sp)
        if (setup.note.isNotEmpty()) Text(setup.note, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp)
        if (keys == SetupKeys.CHOICE && !roomy) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                setup.actions.forEachIndexed { index, action ->
                    SetupKey(action, filled = index == 0, outlined = index != 0, onTap = onTap, modifier = Modifier.weight(1f))
                }
            }
        } else {
            setup.actions.forEachIndexed { index, action ->
                val outlined = when (keys) {
                    SetupKeys.CHOICE -> index != 0
                    SetupKeys.OUTLINED_ONLY -> index == 0
                    SetupKeys.STACKED -> index == 0 && progressive
                }
                SetupKey(action, filled = index == 0 && !outlined && !progressive, outlined = outlined || (index == 0 && progressive), onTap = onTap)
            }
        }
    }
}

@Composable
private fun SetupKey(action: RoomAction, filled: Boolean, outlined: Boolean, onTap: (String) -> Unit, modifier: Modifier = Modifier.fillMaxWidth()) {
    val shell = appAccent("")
    Text(
        action.label,
        color = when {
            !action.enabled -> Surface.meta
            filled -> shell.onFill
            outlined -> Surface.ink
            else -> Surface.meta
        },
        fontSize = 16.sp,
        fontWeight = if (filled || outlined) FontWeight.SemiBold else FontWeight.Medium,
        textAlign = TextAlign.Center,
        modifier = modifier
            .heightIn(min = CHAT_TARGET)
            .wrapContentHeight(Alignment.CenterVertically)
            .then(
                when {
                    filled -> Modifier.clip(CircleShape).background(if (action.enabled) shell.fill else Surface.border)
                    outlined -> Modifier.clip(CircleShape).border(1.dp, Surface.border, CircleShape)
                    else -> Modifier
                },
            )
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .testTag(action.selector_id)
            .padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

@Composable
internal fun ChatBannerCard(banner: RoomChatBanner, onTap: (String) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .border(1.dp, Surface.border, RoundedCornerShape(16.dp))
            .padding(start = 14.dp, top = 4.dp, bottom = 4.dp, end = 8.dp)
            .testTag("chat-banner"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
            Text(banner.title, color = Surface.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            if (banner.meta.isNotEmpty()) Text(banner.meta, color = Surface.meta, fontSize = 13.sp)
        }
        banner.action?.let { action ->
            val shell = appAccent("")
            Text(
                action.label,
                color = if (action.enabled) shell.onFill else Surface.meta,
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier
                    .heightIn(min = CHAT_TARGET)
                    .wrapContentHeight(Alignment.CenterVertically)
                    .clip(CircleShape)
                    .background(if (action.enabled) shell.fill else Surface.border)
                    .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
                    .testTag(action.selector_id)
                    .padding(horizontal = 16.dp, vertical = 8.dp),
            )
        }
    }
}
