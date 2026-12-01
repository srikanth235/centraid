package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import centraid.core.v1.AssistChip
import centraid.core.v1.AssistChipKind
import centraid.core.v1.AssistChipTapRequest
import centraid.core.v1.AssistGuide
import centraid.core.v1.AssistRequest
import centraid.core.v1.Request
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomFacts
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.StatusChipView
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import java.util.TimeZone

/**
 * CHAT'S CONVERSATION (`PartChatThread.dc.html`): the member's words in ink bubbles on the right,
 * answers as unframed prose, the items an answer named as cards with their app's bar and name, and
 * the composer. Rust states every word and whether sending works.
 */
@Composable
internal fun RoomChatThreadBlock(
    thread: RoomChatThread,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    // The composer sits at the foot of the page, above the band, as on main's board.
    val foot = (LocalConfiguration.current.screenHeightDp - 240).coerceAtLeast(0).dp
    Column(
        modifier.padding(horizontal = KitGeometry.GUTTER).fillMaxWidth().heightIn(min = foot),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        thread.messages.forEach { message -> ChatMessage(message, onTap) }
        thread.composer?.let {
            Spacer(Modifier.weight(1f))
            ChatComposer(it)
        }
    }
}

@Composable
private fun ChatMessage(message: RoomChatMessage, onTap: (String) -> Unit) {
    val shell = appAccent("")
    if (message.mine) {
        Box(Modifier.fillMaxWidth().padding(start = 64.dp), contentAlignment = Alignment.CenterEnd) {
            Text(
                message.text,
                color = shell.onFill,
                fontSize = 16.sp,
                modifier = Modifier
                    .clip(RoundedCornerShape(20.dp, 20.dp, 6.dp, 20.dp))
                    .background(shell.fill)
                    .padding(horizontal = 14.dp, vertical = 10.dp),
            )
        }
    } else if (message.text.isNotEmpty()) {
        Text(message.text, color = Surface.ink, fontSize = 16.sp, lineHeight = 23.sp)
    }
    if (message.chips.isNotEmpty()) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = if (message.mine) Arrangement.spacedBy(6.dp, Alignment.End) else Arrangement.spacedBy(6.dp),
        ) {
            message.chips.forEach { StatusChipView(it) }
        }
    }
    message.items.forEach { ChatItemCard(it, onTap) }
}

@Composable
private fun ChatItemCard(item: RoomChatItem, onTap: (String) -> Unit) {
    val accent = appAccent(item.app_key)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .border(1.dp, Surface.line, RoundedCornerShape(16.dp))
            .then(if (item.selector_id.isNotEmpty()) Modifier.clickable { onTap(item.selector_id) }.testTag(item.selector_id) else Modifier)
            .alpha(if (item.gone) 0.6f else 1f)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier
                    .width(4.dp)
                    .fillMaxHeight()
                    .clip(RoundedCornerShape(2.dp))
                    .background(if (item.app_key.isEmpty()) Surface.line else accent.fill),
            )
            Column(Modifier.weight(1f).padding(start = 10.dp)) {
                Text(
                    item.title,
                    color = if (item.gone) Surface.meta else Surface.ink,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                if (item.meta.isNotEmpty()) {
                    Text(item.meta, color = Surface.meta, fontSize = 13.sp)
                }
            }
            if (item.app_label.isNotEmpty()) {
                Text(item.app_label, color = accent.text, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }
        }
        item.secret?.let { RoomFactsBlock(RoomFacts(facts = listOf(it)), onTap) }
    }
}

@Composable
private fun ChatComposer(composer: RoomChatComposer, modifier: Modifier = Modifier) {
    val shell = appAccent("")
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            Modifier
                .fillMaxWidth()
                .clip(CircleShape)
                .background(Surface.card)
                .border(1.dp, Surface.border, CircleShape)
                .alpha(if (composer.enabled) 1f else 0.7f)
                .padding(6.dp)
                .semantics(mergeDescendants = true) { contentDescription = composer.placeholder },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(Modifier.size(44.dp).clip(CircleShape).background(Surface.fill), contentAlignment = Alignment.Center) {
                CentraidIcon(iconKey = "Plus", tint = Surface.ink, size = 18.dp)
            }
            Text(composer.placeholder, color = Surface.meta, fontSize = 16.sp, modifier = Modifier.weight(1f))
            Text(
                composer.scope_label,
                color = Surface.ink,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier
                    .clip(CircleShape)
                    .border(1.dp, Surface.border, CircleShape)
                    .padding(horizontal = 10.dp, vertical = 6.dp),
            )
            Box(
                Modifier.size(44.dp).clip(CircleShape).background(if (composer.enabled) shell.fill else Surface.border),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(iconKey = "ArrowUp", tint = if (composer.enabled) shell.onFill else Surface.meta, size = 18.dp)
            }
        }
        if (composer.note.isNotEmpty()) {
            Text(composer.note, color = Surface.meta, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 8.dp))
        }
    }
}

/**
 * Quick-tap chips (`AssistAnswer.chips`) and deep-link guide card (`AssistAnswer.guide`)
 * rendered beneath an assistant reply.
 */
@Composable
internal fun AssistQuickTapBar(
    answer: centraid.core.v1.AssistAnswer,
    onChipTap: (AssistChip) -> Unit,
    onOpenRoute: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    AssistQuickTapBar(
        chips = answer.chips,
        guide = answer.guide,
        onChipTap = onChipTap,
        onOpenRoute = onOpenRoute,
        modifier = modifier,
    )
}

@Composable
internal fun AssistQuickTapBar(
    chips: List<AssistChip>,
    guide: AssistGuide?,
    onChipTap: (AssistChip) -> Unit,
    onOpenRoute: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (guide != null && guide.route.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(Surface.card)
                    .border(1.dp, Surface.line, RoundedCornerShape(14.dp))
                    .clickable { onOpenRoute(guide.route) }
                    .testTag("assist-guide-${guide.id}")
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    guide.title,
                    color = Surface.ink,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
            }
        }
        if (chips.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                chips.forEach { chip ->
                    Text(
                        chip.label,
                        color = Surface.ink,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier
                            .clip(CircleShape)
                            .background(Surface.card)
                            .border(1.dp, Surface.border, CircleShape)
                            .clickable {
                                if (chip.kind == AssistChipKind.ASSIST_CHIP_KIND_OPEN_ROUTE && chip.payload.isNotEmpty()) {
                                    onOpenRoute(chip.payload)
                                } else {
                                    onChipTap(chip)
                                }
                            }
                            .testTag("assist-chip-${chip.id}")
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                    )
                }
            }
        }
    }
}

internal object AssistChipActions {
    fun chipTapRequest(
        sessionId: Long,
        turnId: Long,
        chip: AssistChip,
        timeZone: String = TimeZone.getDefault().id,
    ): Request = Request(
        assist = AssistRequest(
            chip_tap = AssistChipTapRequest(
                session_id = sessionId,
                turn_id = turnId,
                chip_id = chip.id,
                tz = timeZone,
            ),
        ),
    )
}

