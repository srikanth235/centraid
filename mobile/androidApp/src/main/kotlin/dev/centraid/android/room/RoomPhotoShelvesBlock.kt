package dev.centraid.android.room

import androidx.compose.foundation.layout.aspectRatio
import dev.centraid.android.kit.KitLink
import centraid.core.v1.RoomPhotoShelvesLayout
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Dp
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomPhotoShelf
import centraid.core.v1.RoomPhotoShelves
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.ContentImage
import dev.centraid.android.kit.TILE_IMAGE_MAX_DIMENSION
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.kit.rememberLargestText

private val SHELF_SIDE = 150.dp

/** A strip of shelf cards that scrolls sideways (`PartPhotoShelves`); it stacks at the largest text. */
@Composable
internal fun RoomPhotoShelvesBlock(strip: RoomPhotoShelves, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val resolver = LocalRoomPhotoContentResolver.current
    val refs = remember(strip.shelves) {
        strip.shelves.mapNotNull { it.cover?.ref }.filter(::shouldResolvePhotoReference)
    }
    var resolved by remember(resolver.scopeKey, refs) { mutableStateOf<Map<String, String>>(emptyMap()) }
    LaunchedEffect(resolver.scopeKey, refs) {
        if (resolver.scopeKey.isNotEmpty() && refs.isNotEmpty()) resolved = resolver.resolveCovers(refs)
    }
    val inSection = LocalBlockInSection.current
    val side = when {
        LocalBlockInCard.current -> KitGeometry.CARD_INSET
        inSection -> 0.dp
        else -> KitGeometry.GUTTER
    }
    if (strip.layout == RoomPhotoShelvesLayout.ROOM_PHOTO_SHELVES_LAYOUT_GRID && !rememberLargestText()) {
        Column(
            modifier.fillMaxWidth().padding(horizontal = side).testTag("block-photo-shelves"),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            strip.shelves.chunked(2).forEach { pair ->
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    pair.forEach { Box(Modifier.weight(1f)) { ShelfCard(it, resolved, onTap, fill = true) } }
                    if (pair.size == 1) Box(Modifier.weight(1f))
                }
            }
        }
    } else if (rememberLargestText()) {
        Column(
            modifier.padding(horizontal = side).testTag("block-photo-shelves"),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            strip.shelves.forEach { ShelfCard(it, resolved, onTap) }
        }
    } else {
        Row(
            modifier
                .then(if (inSection) Modifier.bleedMargins(KitGeometry.GUTTER) else Modifier)
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = if (inSection) KitGeometry.GUTTER else side)
                .testTag("block-photo-shelves"),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            strip.shelves.forEach { ShelfCard(it, resolved, onTap) }
        }
    }
}

private fun Modifier.bleedMargins(margin: Dp): Modifier = layout { measurable, constraints ->
    val side = margin.roundToPx()
    val width = constraints.maxWidth + side * 2
    val placeable = measurable.measure(constraints.copy(minWidth = width, maxWidth = width))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-side, 0) }
}

@Composable
private fun ShelfCard(shelf: RoomPhotoShelf, resolved: Map<String, String>, onTap: (String) -> Unit, fill: Boolean = false) {
    val shape = RoundedCornerShape(16.dp)
    val stacked = rememberLargestText()
    Column(
        (if (stacked || fill) Modifier.fillMaxWidth() else Modifier.width(SHELF_SIDE))
            .then(if (fill) Modifier.clip(RoundedCornerShape(20.dp)).background(Surface.card) else Modifier)
            .clickable { onTap(shelf.selector_id) }
            .semantics { contentDescription = shelf.a11y_label }
            .testTag(shelf.selector_id),
        verticalArrangement = Arrangement.spacedBy(if (fill) 8.dp else 6.dp),
    ) {
        Box(
            (if (fill) Modifier.fillMaxWidth().aspectRatio(1.82f) else Modifier.size(SHELF_SIDE))
                .then(if (fill) Modifier else Modifier.clip(shape))
                .background(Surface.fill),
            contentAlignment = Alignment.Center,
        ) {
            val path = shelf.cover?.ref?.let { resolved[it] }
            if (!path.isNullOrEmpty()) {
                ContentImage(path = path, maxDimension = TILE_IMAGE_MAX_DIMENSION)
            } else {
                val glyph = shelf.glyph
                CentraidIcon(
                    iconKey = glyph?.icon.orEmpty(),
                    tint = appAccent(glyph?.hue_key.orEmpty()).text,
                    size = 28.dp,
                )
            }
        }
        Column(if (fill) Modifier.padding(start = 14.dp, end = 14.dp, bottom = 12.dp) else Modifier) {
            Text(
                shelf.title,
                style = kitTextStyle(KitType.Key),
                color = Surface.ink,
                maxLines = if (stacked) Int.MAX_VALUE else 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(shelf.count_label, style = kitTextStyle(KitType.Meta), color = Surface.meta)
            shelf.action?.takeIf { it.label.isNotEmpty() }?.let { action ->
                if (fill) {
                    Text(
                        action.label,
                        style = kitTextStyle(KitType.Key),
                        color = Surface.ink,
                        modifier = Modifier
                            .heightIn(min = KitGeometry.ROW_MIN)
                            .wrapContentHeight(Alignment.CenterVertically)
                            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
                            .testTag(action.selector_id),
                    )
                } else {
                    KitLink(
                        label = action.label,
                        onClick = { onTap(action.selector_id) },
                        enabled = action.enabled,
                        dense = true,
                        modifier = Modifier.testTag(action.selector_id),
                    )
                }
            }
        }
    }
}
