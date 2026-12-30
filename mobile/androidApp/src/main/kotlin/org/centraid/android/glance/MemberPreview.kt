package org.centraid.android.glance

import android.content.Context
import android.graphics.Bitmap
import android.widget.FrameLayout
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import centraid.core.v1.MemberWidgetCard
import centraid.core.v1.MemberWidgetDrawing
import centraid.core.v1.RoomWidgetGallery
import centraid.core.v1.RoomWidgetTile
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.centraid.android.kit.Surface
import org.centraid.android.kit.decodeContentPicture
import org.centraid.android.room.DocPreview
import org.centraid.android.room.LocalRoomPhotoContentResolver
import org.centraid.android.room.RoomClient
import org.centraid.android.room.loadDocPreview
import java.util.UUID

/** The pictures widgets show, each once and no larger than its tile. */
internal class WidgetPictures(cards: Collection<MemberWidgetCard>) {
    private class Wanted(val hash: String, val media: String, val edge: Int)

    private val wanted = buildMap<String, Wanted> {
        for (card in cards) {
            val edge = when (card.drawing) {
                MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PHOTO -> if (card.size.value == 1) 512 else 1024
                MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PAGE -> 480
                else -> 288
            }
            for (picture in listOf(card.picture) + card.rows.map { it.picture }) {
                val key = picture?.run { photo_id.ifEmpty { hash } }.orEmpty()
                if (picture == null || key.isEmpty()) continue
                put(key, Wanted(picture.hash, picture.media_type, maxOf(edge, get(key)?.edge ?: 0)))
            }
        }
    }
    val keys: Set<String> get() = wanted.keys

    suspend fun load(
        context: Context, paths: suspend (List<String>) -> Map<String, String>, file: suspend (String) -> String?,
    ): Map<String, Bitmap> {
        if (wanted.isEmpty()) return emptyMap()
        val photos = wanted.filterValues { it.hash.isEmpty() || it.media.startsWith("image/") }.keys.toList()
        val found = if (photos.isEmpty()) emptyMap() else paths(photos)
        return wanted.mapNotNull { (key, want) ->
            val path = found[key] ?: want.hash.takeIf(String::isNotEmpty)?.let { hash ->
                (loadDocPreview(hash, want.media, { context.cacheDir }, resolve = file) as? DocPreview.Picture)?.path
            }
            val image = path?.let { withContext(Dispatchers.IO) { decodeContentPicture(context.contentResolver, it, want.edge) } }
            image?.asAndroidBitmap()?.let { key to it }
        }.toMap()
    }
}

internal suspend fun widgetPictures(context: Context, rooms: RoomClient, cards: Collection<MemberWidgetCard>): Map<String, Bitmap> {
    val pictures = WidgetPictures(cards)
    if (pictures.keys.isEmpty()) return emptyMap()
    val key = UUID.randomUUID().toString()
    rooms.activatePhotoResolutionScope(key)
    return try {
        pictures.load(context, { rooms.resolvePhotoPaths(key, it) }, rooms::documentFile)
    } finally {
        rooms.clearPhotoResolutionScope(key)
    }
}

@Composable
private fun rememberPictures(cards: List<MemberWidgetCard>): Map<String, Bitmap> {
    val context = LocalContext.current
    val resolver = LocalRoomPhotoContentResolver.current
    val pictures = remember(cards) { WidgetPictures(cards) }
    val found by produceState(emptyMap<String, Bitmap>(), pictures.keys, resolver.scopeKey) {
        value = pictures.load(context, resolver::resolveCovers, resolver.documentFile)
    }
    return found
}

/** One widget as it will stand on the Home Screen. Nothing in it can be tapped yet. */
@Composable
private fun StillWidget(card: MemberWidgetCard, pictures: Map<String, Bitmap>, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    AndroidView(
        factory = { FrameLayout(it) },
        modifier = modifier
            .size(if (card.size.value == 1) 158.dp else 338.dp, if (card.size.value == 3) 354.dp else 158.dp),
    ) { host ->
        val shown = card to pictures
        if (host.tag != shown) {
            host.tag = shown
            host.removeAllViews()
            host.addView(MemberViews.draw(context, card, pictures, "", 0).apply(context, host))
        }
    }
}

/** Where the wallpaper behind a page's header and preview ends. */
internal class WidgetWall {
    var bottom by mutableFloatStateOf(0f)
    var top by mutableFloatStateOf(0f)
}

internal val LocalWidgetWall = staticCompositionLocalOf<WidgetWall?> { null }

/** The widget being made, on the wallpaper that runs up behind the page's header. */
@Composable
internal fun MemberPreview(card: MemberWidgetCard, modifier: Modifier) {
    val wall = LocalWidgetWall.current
    val pictures = rememberPictures(listOf(card))
    if (wall != null) DisposableEffect(wall) { onDispose { wall.bottom = 0f } }
    Box(
        modifier.fillMaxWidth()
            .onGloballyPositioned { wall?.bottom = it.positionInRoot().y + it.size.height }
            .clearAndSetSemantics { contentDescription = card.spoken },
        contentAlignment = Alignment.TopCenter,
    ) {
        StillWidget(card, pictures, Modifier.padding(top = 8.dp, bottom = 50.dp))
        Box(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(24.dp)
                .background(Surface.page, RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)),
        )
    }
}

/** The widgets to choose from. Two small ones share a row. */
@Composable
internal fun MemberGallery(gallery: RoomWidgetGallery, onTap: (String) -> Unit, modifier: Modifier) {
    val pictures = rememberPictures(gallery.tiles.mapNotNull { it.card })
    val rows = remember(gallery) {
        buildList<MutableList<RoomWidgetTile>> {
            var alone: MutableList<RoomWidgetTile>? = null
            for (tile in gallery.tiles) {
                val small = tile.card?.size?.value == 1
                val held = alone
                if (small && held != null) {
                    held += tile
                    alone = null
                } else {
                    val row = mutableListOf(tile)
                    if (small) alone = row
                    add(row)
                }
            }
        }
    }
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        Column(Modifier.width(338.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            for (row in rows) {
                Row(horizontalArrangement = Arrangement.spacedBy(22.dp)) {
                    for (tile in row) {
                        val card = tile.card ?: continue
                        Box {
                            StillWidget(card, pictures, Modifier.clearAndSetSemantics {})
                            Box(
                                Modifier.matchParentSize().clip(RoundedCornerShape(24.dp))
                                    .testTag(tile.selector_id)
                                    .clickable(role = Role.Button) { onTap(tile.selector_id) }
                                    .semantics { contentDescription = card.spoken },
                            )
                        }
                    }
                }
            }
        }
    }
}

/** Hills at morning, or at night, from above the header down to the end of the preview. */
internal fun Modifier.widgetWall(wall: WidgetWall?, dark: Boolean, above: Float): Modifier = if (wall == null) this else
    onGloballyPositioned { wall.top = it.positionInRoot().y }.drawBehind {
        val end = wall.bottom - wall.top
        if (wall.bottom <= 0f || end <= -above) return@drawBehind
        drawRect(Color(if (dark) 0xFF1B2B33 else 0xFFBFD3D6), Offset(0f, -above), Size(size.width, end + above))
        val wide = size.width / 390
        hills(end - 230.dp.toPx(), wide, end, if (dark) 0xFF24404A else 0xFF8FB0B0) {
            moveTo(0f, 100f)
            cubicTo(60f, 40f, 110f, 30f, 170f, 70f)
            cubicTo(230f, 110f, 290f, 110f, 390f, 30f)
        }
        hills(end - 110.dp.toPx(), wide, end, if (dark) 0xFF17303A else 0xFF5E8786) {
            moveTo(0f, 50f)
            cubicTo(80f, 0f, 150f, 20f, 220f, 56f)
            cubicTo(290f, 92f, 330f, 76f, 390f, 36f)
        }
    }

private fun androidx.compose.ui.graphics.drawscope.DrawScope.hills(
    top: Float, wide: Float, end: Float, color: Long, line: Path.() -> Unit,
) {
    val tall = density
    val path = Path().apply {
        line()
        lineTo(390f, (end - top) / tall)
        lineTo(0f, (end - top) / tall)
        close()
    }
    translate(0f, top) { scale(wide, tall, Offset.Zero) { drawPath(path, Color(color)) } }
}
