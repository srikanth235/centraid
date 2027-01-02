package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatFace
import centraid.core.v1.RoomChatPhotos
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomMark
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.HoldGridText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.LocalRowGround
import org.centraid.android.kit.Surface
import org.centraid.android.kit.filledClickable
import org.centraid.android.kit.grown
import org.centraid.android.kit.kitBorderedCard
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.room.LocalSearchPhotoPaths
import org.centraid.android.room.PhotoMotion
import org.centraid.android.room.PhotoTileCell
import org.centraid.android.room.RoomHairline
import org.centraid.android.room.RoomMarkView
import org.centraid.android.room.RoomRowBlock

@Composable
internal fun ChatRows(reply: RoomChatReply, onTap: (String) -> Unit) {
    Column(Modifier.fillMaxWidth().kitBorderedCard(borderColor = Surface.line).testTag("chat-rows")) {
        CompositionLocalProvider(LocalRowGround provides Surface.card) {
            reply.rows.forEachIndexed { index, row ->
                if (index > 0) RoomHairline()
                RoomRowBlock(row, onTap, hairline = false)
            }
        }
        listOfNotNull(reply.more, reply.add).forEachIndexed { index, action ->
            if (index > 0 || reply.rows.isNotEmpty()) RoomHairline()
            ChatRowKey(action, onTap)
        }
    }
}

@Composable
private fun ChatRowKey(action: RoomAction, onTap: (String) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .testTag(action.selector_id)
            .padding(start = 12.dp, end = KitGeometry.GUTTER, top = 8.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(KitGeometry.GUTTER),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(32.dp.grown()), contentAlignment = Alignment.Center) {
            if (action.icon.isNotEmpty()) CentraidIcon(action.icon, tint = Surface.body, size = 20.dp.grown())
        }
        ChatText(action.label, KitType.Row, Surface.body, Modifier.weight(1f))
    }
}

@Composable
internal fun ChatPhotos(photos: RoomChatPhotos, onTap: (String) -> Unit) {
    val paths = LocalSearchPhotoPaths.current
    val motion = remember { PhotoMotion() }
    val tiles = photos.tiles.take(TILES)
    if (tiles.isEmpty()) return
    Layout(
        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).testTag("chat-photos"),
        content = {
            tiles.forEachIndexed { index, tile ->
                Box {
                    PhotoTileCell(tile, paths, motion, null, null, onTap, null, Modifier.fillMaxSize())
                    if (index == tiles.lastIndex) photos.more?.let { ChatMorePhotos(it, onTap, Modifier.align(Alignment.BottomEnd)) }
                }
            }
        },
    ) { measurables, constraints ->
        val gap = 3.dp.roundToPx()
        val line = 118.dp.roundToPx()
        val width = constraints.maxWidth
        val beside = (measurables.size - 1).coerceIn(0, 2)
        val under = measurables.size - 1 - beside
        val large = if (beside == 0) width else (width - 2 * gap) / 3 * 2 + gap
        val tall = 2 * line + gap
        val each = if (beside == 2) line else tall
        val slot = if (under == 0) 0 else (width - (under - 1) * gap) / under
        val placed = measurables.mapIndexed { index, tile ->
            when (index) {
                0 -> tile.measure(Constraints.fixed(large, tall))
                in 1..beside -> tile.measure(Constraints.fixed(width - large - gap, each))
                measurables.lastIndex -> tile.measure(Constraints.fixed(width - (under - 1) * (slot + gap), line))
                else -> tile.measure(Constraints.fixed(slot, line))
            }
        }
        layout(width, if (under == 0) tall else tall + gap + line) {
            placed.forEachIndexed { index, tile ->
                when (index) {
                    0 -> tile.placeRelative(0, 0)
                    in 1..beside -> tile.placeRelative(large + gap, (index - 1) * (each + gap))
                    else -> tile.placeRelative((index - 1 - beside) * (slot + gap), tall + gap)
                }
            }
        }
    }
}

@Composable
private fun ChatMorePhotos(more: RoomAction, onTap: (String) -> Unit, modifier: Modifier) {
    Box(
        modifier
            .sizeIn(minWidth = CHAT_TARGET, minHeight = CHAT_TARGET)
            .filledClickable(more.enabled, role = Role.Button) { onTap(more.selector_id) }
            .testTag(more.selector_id)
            .padding(8.dp),
        contentAlignment = Alignment.BottomEnd,
    ) {
        Box(
            Modifier.heightIn(min = 28.dp).clip(CircleShape).background(Surface.ink).padding(horizontal = 10.dp),
            contentAlignment = Alignment.Center,
        ) {
            HoldGridText {
                Text(
                    more.label,
                    style = kitTextStyle(KitType.Subtitle).copy(fontWeight = FontWeight.SemiBold).asWritten(),
                    color = Surface.page,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
internal fun ChatFaces(faces: List<RoomChatFace>, onTap: (String) -> Unit) {
    val across = if (rememberLargestText()) 1 else if (faces.size == 3) 3 else 2
    Column(Modifier.fillMaxWidth().testTag("chat-faces"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        faces.chunked(across).forEach { line ->
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                line.forEach { ChatFaceCard(it, onTap, Modifier.weight(1f).fillMaxHeight()) }
                repeat(across - line.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun ChatFaceCard(face: RoomChatFace, onTap: (String) -> Unit, modifier: Modifier) {
    Column(
        modifier
            .kitBorderedCard(RoundedCornerShape(20.dp), Surface.line)
            .clickable(role = Role.Button) { onTap(face.selector_id) }
            .testTag(face.selector_id)
            .padding(horizontal = 10.dp, vertical = 16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        face.initials?.let { RoomMarkView(RoomMark(initials = it), onTap, size = 72.dp) }
        KitText(face.name, KitType.Key, Surface.ink, Modifier.padding(top = 10.dp), textAlign = TextAlign.Center)
        if (face.detail.isNotEmpty()) KitText(face.detail, KitType.Subtitle, Surface.meta, textAlign = TextAlign.Center)
    }
}

private const val TILES = 6
