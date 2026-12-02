package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomPhotoShelf
import centraid.core.v1.RoomPhotoShelves
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.ContentImage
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
        if (resolver.scopeKey.isNotEmpty() && refs.isNotEmpty()) resolved = resolver.resolve(refs)
    }
    if (rememberLargestText()) {
        Column(
            modifier.padding(horizontal = KitGeometry.GUTTER).testTag("block-photo-shelves"),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            strip.shelves.forEach { ShelfCard(it, resolved, onTap) }
        }
    } else {
        Row(
            modifier
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = KitGeometry.GUTTER)
                .testTag("block-photo-shelves"),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            strip.shelves.forEach { ShelfCard(it, resolved, onTap) }
        }
    }
}

@Composable
private fun ShelfCard(shelf: RoomPhotoShelf, resolved: Map<String, String>, onTap: (String) -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    val stacked = rememberLargestText()
    Column(
        (if (stacked) Modifier.fillMaxWidth() else Modifier.width(SHELF_SIDE))
            .clickable { onTap(shelf.selector_id) }
            .semantics { contentDescription = shelf.a11y_label }
            .testTag(shelf.selector_id),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier
                .size(SHELF_SIDE)
                .clip(shape)
                .background(Surface.fill),
            contentAlignment = Alignment.Center,
        ) {
            val path = shelf.cover?.ref?.let { resolved[it] }
            if (!path.isNullOrEmpty()) {
                ContentImage(path = path)
            } else {
                val glyph = shelf.glyph
                CentraidIcon(
                    iconKey = glyph?.icon.orEmpty(),
                    tint = appAccent(glyph?.hue_key.orEmpty()).text,
                    size = 28.dp,
                )
            }
        }
        Column {
            Text(
                shelf.title,
                style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                color = Surface.ink,
                maxLines = if (stacked) Int.MAX_VALUE else 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(shelf.count_label, style = kitTextStyle(KitType.Meta), color = Surface.meta)
        }
    }
}
