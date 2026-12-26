package org.centraid.android.room

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomSectionStyle
import org.centraid.android.kit.KitGeometry

internal class RoomListItem(
    val block: RoomBlock,
    val group: RoomSection? = null,
    val first: Boolean = false,
    val last: Boolean = false,
    val cards: List<RoomDocCard> = emptyList(),
) {
    val anchor: String get() = cards.firstOrNull()?.selector_id ?: block.selectorIdOf()
}

private fun RoomBlock.selectorIdOf(): String = when {
    section != null -> section!!.selector_id
    row != null -> row!!.selector_id
    choice != null -> choice!!.selector_id
    figure != null -> figure!!.selector_id
    media != null -> media!!.selector_id
    menu != null -> menu!!.selector_id
    earlier_versions != null -> earlier_versions!!.selector_id
    origin != null -> origin!!.selector_id
    note_editor != null -> note_editor!!.selector_id
    chart != null -> chart!!.selector_id
    else -> ""
}

internal fun roomListItems(
    blocks: List<RoomBlock>,
    docColumns: Int,
    wholeSectionAnchor: String? = null,
): List<RoomListItem> = buildList {
    for (block in blocks) {
        val group = block.section
        if (group == null || group.pinned || group.style == RoomSectionStyle.ROOM_SECTION_STYLE_CARD ||
            group.hue_key.isNotEmpty() || group.blocks.isEmpty() || group.selector_id == wholeSectionAnchor
        ) {
            add(RoomListItem(block))
            continue
        }
        val docs = group.blocks.singleOrNull()?.doc_cards?.cards.orEmpty()
        when {
            docs.isNotEmpty() && !group.grouped -> {
                add(RoomListItem(block, group))
                val lines = docs.chunked(docColumns)
                lines.forEachIndexed { index, cards ->
                    add(RoomListItem(group.blocks.single(), group, index == 0, index == lines.lastIndex, cards))
                }
            }
            group.blocks.all { it.row?.move_selector_id == "" && it.row?.box_hue == "" } -> {
                add(RoomListItem(block, group))
                group.blocks.forEachIndexed { index, child ->
                    add(RoomListItem(child, group, index == 0, index == group.blocks.lastIndex))
                }
            }
            else -> add(RoomListItem(block))
        }
    }
}

internal fun roomAnchorIndex(
    selector: String,
    anchors: List<String>,
    items: List<RoomListItem>,
    leadingItems: Int,
): Int {
    val direct = anchors.indexOf(selector)
    if (direct >= 0) return direct
    val line = items.indexOfFirst { item -> item.cards.any { it.selector_id == selector } }
    return if (line >= 0) leadingItems + line else -1
}

@Composable
internal fun RoomSectionItem(
    item: RoomListItem,
    docColumns: Int,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
) {
    val group = requireNotNull(item.group)
    if (item.block.section != null) {
        RoomSectionBlock(group, onTap, onChange, headingOnly = true)
        return
    }
    val documents = item.cards.isNotEmpty()
    val gap = if (item.last) group.verticalInset() + 8.dp else if (documents) 0.dp else GROUP_GAP
    Column(
        Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER).padding(bottom = gap),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (documents) {
            RoomDocCardLine(
                item.cards,
                docColumns,
                onTap,
                Modifier.padding(top = if (item.first) 8.dp else 0.dp, bottom = 8.dp)
                    .then(if (item.first) Modifier.testTag("block-doc-cards") else Modifier),
            )
        } else {
            GroupedRow(first = item.first, last = item.last) {
                RoomRowBlock(requireNotNull(item.block.row), onTap, hairline = false)
            }
        }
        if (item.last) NextPageFoot(group.next_page_selector_id, group.next_page_failed, onTap)
    }
}
