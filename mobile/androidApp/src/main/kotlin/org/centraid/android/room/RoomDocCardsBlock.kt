package org.centraid.android.room

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberLargestText

internal const val DOC_COLUMNS = 3
private val TILE_RADIUS = 20.dp
private val TILE_PREVIEW_RADIUS = 12.dp

/**
 * Docs' Recents (`Docs.dc.html`): cards three to a row, each the kind's glyph on a quiet tile with
 * its badge, then the name and when it changed. One to a row at the largest text sizes.
 */
@Composable
internal fun RoomDocCardsBlock(cards: RoomDocCards, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val columns = if (rememberLargestText()) 1 else DOC_COLUMNS
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = blockMargin(), vertical = 8.dp)
            .testTag("block-doc-cards"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        cards.cards.chunked(columns).forEach { line ->
            RoomDocCardLine(line, columns, onTap)
        }
    }
}

@Composable
internal fun RoomDocCardLine(
    line: List<RoomDocCard>,
    columns: Int,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    // One small centred card to a row at the largest text, so two documents stay in view.
    Row(modifier.fillMaxWidth(if (columns == 1) 0.62f else 1f), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        line.forEach { card -> DocCard(card, onTap, Modifier.weight(1f)) }
        repeat(columns - line.size) { Spacer(Modifier.weight(1f)) }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DocCard(card: RoomDocCard, onTap: (String) -> Unit, modifier: Modifier) {
    val shape = RoundedCornerShape(TILE_PREVIEW_RADIUS)
    val thumbPath = rememberResolvedPath(card.thumb?.ref)
    val docPreview = rememberDocPreview(card.thumb)
    var menuOpen by remember { mutableStateOf(false) }
    val menu = card.menu
    Column(
        modifier
            .clip(RoundedCornerShape(TILE_RADIUS))
            .background(Surface.card)
            .combinedClickable(
                onClick = { onTap(card.selector_id) },
                onLongClick = if (menu != null) ({ menuOpen = true }) else null,
            )
            .semantics { contentDescription = card.a11y_label }
            .testTag(card.selector_id)
            .padding(start = 8.dp, top = 8.dp, end = 8.dp, bottom = 10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .aspectRatio(0.94f)
                .clip(shape)
                .background(Surface.card)
                .border(KitGeometry.HAIRLINE, Surface.border, shape),
            contentAlignment = Alignment.Center,
        ) {
            if (docPreview is DocPreview.Lines && card.badge.isNotEmpty()) {
                Column(Modifier.fillMaxSize()) {
                    Box(Modifier.weight(1f).clip(shape)) { DocPreviewFill(docPreview) }
                    FileBadge(card.badge)
                }
            } else if (docPreview != null) {
                val page = docPreview is DocPreview.Picture && !card.thumb?.media_type.orEmpty().startsWith("image/")
                Box(Modifier.padding(if (page) 10.dp else 0.dp)) { DocPreviewFill(docPreview, fit = page) }
            } else if (thumbPath != null) {
                ContentImage(path = thumbPath)
            } else {
                val glyph = card.glyph
                CentraidIcon(
                    iconKey = glyph?.icon.orEmpty(),
                    tint = appAccent(glyph?.hue_key.orEmpty()).text,
                    size = 28.dp,
                )
            }
            if (card.badge.isNotEmpty() && docPreview !is DocPreview.Lines) {
                FileBadge(card.badge, Modifier.align(Alignment.BottomStart))
            }
            if (card.picking) {
                RoomPickBox(card.selected, Modifier.align(Alignment.TopEnd).padding(8.dp).background(Surface.card, CircleShape))
            }
        }
        Text(
            card.title,
            style = kitTextStyle(KitType.Meta),
            color = Surface.ink,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            card.meta,
            style = kitTextStyle(KitType.Meta),
            color = Surface.meta,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        if (menu != null) {
            RoomDropdownMenu(menu, expanded = menuOpen, onDismiss = { menuOpen = false }, onTap = { menuOpen = false; onTap(it) })
        }
    }
}

@Composable
private fun FileBadge(label: String, modifier: Modifier = Modifier) {
    Text(
        label,
        style = kitTextStyle(KitType.Badge).copy(fontWeight = FontWeight.Bold),
        color = Surface.page,
        modifier = modifier
            .padding(8.dp)
            .clip(RoundedCornerShape(5.dp))
            .background(Surface.ink)
            .padding(horizontal = 6.dp, vertical = 2.dp),
    )
}
