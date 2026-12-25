package org.centraid.android.room

import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomPhotoCamera
import centraid.core.v1.RoomPhotoFact
import centraid.core.v1.RoomPhotoInfo
import centraid.core.v1.RoomPhotoViewer
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle

/**
 * THE PANEL UNDER THE PHOTO when Info is open: the caption field, the capture line with its Adjust
 * link, the file name, the camera card, then the details blocks (the place card, albums, tags). It
 * has no header and no Done: a swipe down closes it.
 */
@Composable
internal fun PhotoViewerInfoPanel(
    viewer: RoomPhotoViewer,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val info = viewer.info
    Column(
        modifier.fillMaxWidth().testTag("photo-viewer-details"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (info != null) {
            info.caption?.let { field ->
                Box(Modifier.padding(horizontal = KitGeometry.GUTTER)) {
                    RoomFieldView(field = field, onTap = onTap, onChange = onChange)
                }
            }
            Row(
                Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    info.when_line,
                    style = kitTextStyle(KitType.Row),
                    color = Surface.ink,
                    modifier = Modifier.weight(1f).testTag("photo-viewer-when"),
                )
                info.adjust?.let { adjust ->
                    Text(
                        adjust.label,
                        style = kitTextStyle(KitType.Key),
                        color = appAccent("photos").text,
                        modifier = Modifier
                            .heightIn(min = KitGeometry.ROW_MIN)
                            .wrapContentHeight(Alignment.CenterVertically)
                            .clickable { onTap(adjust.selector_id) }
                            .padding(start = 12.dp)
                            .testTag(adjust.selector_id),
                    )
                }
            }
            if (info.file_name.isNotEmpty()) {
                KitText(
                    info.file_name,
                    KitType.Row,
                    Surface.ink,
                    Modifier.padding(horizontal = KitGeometry.GUTTER).testTag("photo-viewer-file-name"),
                )
            }
            info.camera?.let { CameraCard(it) }
            DetailsCard(info, onTap, onChange)
        }
        viewer.details.forEach { block ->
            RoomBlockView(block = block, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
        }
    }
}

@Composable
private fun CameraCard(camera: RoomPhotoCamera) {
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .kitCard()
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 14.dp)
            .testTag("photo-viewer-camera"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            if (camera.model.isNotEmpty()) {
                Text(
                    camera.model,
                    style = kitTextStyle(KitType.Key),
                    color = Surface.ink,
                    modifier = Modifier.weight(1f),
                )
            } else {
                KitText(camera.size_line, KitType.Meta, Surface.meta, Modifier.weight(1f))
            }
            if (camera.format.isNotEmpty()) {
                KitText(
                    camera.format,
                    KitType.Badge,
                    Surface.meta,
                    Modifier
                        .border(KitGeometry.HAIRLINE, Surface.border, CircleShape)
                        .padding(horizontal = 8.dp, vertical = 2.dp),
                )
            }
        }
        if (camera.lens.isNotEmpty()) KitText(camera.lens, KitType.Meta, Surface.meta)
        if (camera.model.isNotEmpty() && camera.size_line.isNotEmpty()) KitText(camera.size_line, KitType.Meta, Surface.meta)
        if (camera.exposure.isNotEmpty()) {
            HorizontalDivider(color = Surface.line)
            KitText(camera.exposure.joinToString(" · "), KitType.Meta, Surface.ink)
        }
    }
}

/** Place, Albums and the tags in one white card, a hairline between them. */
@Composable
private fun DetailsCard(info: RoomPhotoInfo, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    val tags = info.tags
    if (info.facts.isEmpty() && tags == null) return
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .kitCard()
            .testTag("photo-viewer-facts"),
    ) {
        info.facts.forEachIndexed { index, fact ->
            if (index > 0) HorizontalDivider(color = Surface.line)
            FactRow(fact, onTap)
        }
        if (tags != null) {
            if (info.facts.isNotEmpty()) HorizontalDivider(color = Surface.line)
            Row(
                Modifier.fillMaxWidth().padding(horizontal = KitGeometry.CARD_INSET, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                CentraidIcon("Tag", tint = Surface.meta, size = 18.dp)
                RoomTagsBlock(tags, onTap, onChange, Modifier.weight(1f), inset = false, onCard = true)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FactRow(fact: RoomPhotoFact, onTap: (String) -> Unit) {
    val tap = if (fact.selector_id.isEmpty()) Modifier else Modifier.clickable { onTap(fact.selector_id) }
    Column(Modifier.fillMaxWidth().testTag(fact.selector_id.ifEmpty { "photo-viewer-fact" })) {
        Row(
            Modifier.fillMaxWidth().then(tap).padding(horizontal = KitGeometry.CARD_INSET, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CentraidIcon(fact.icon, tint = if (fact.accent) appAccent("photos").text else Surface.meta, size = 18.dp)
            Column(Modifier.weight(1f)) {
                KitText(fact.label, KitType.Meta, Surface.meta)
                KitText(fact.value_, KitType.Row, Surface.ink)
            }
        }
        if (fact.links.isNotEmpty()) {
            FlowRow(
                Modifier.fillMaxWidth().padding(start = KitGeometry.CARD_INSET + 30.dp, end = KitGeometry.CARD_INSET, bottom = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                fact.links.forEach { link ->
                    Text(
                        link.label,
                        style = kitTextStyle(KitType.Key),
                        color = appAccent("photos").text,
                        modifier = Modifier
                            .heightIn(min = KitGeometry.ROW_MIN)
                            .wrapContentHeight(Alignment.CenterVertically)
                            .clickable { onTap(link.selector_id) }
                            .testTag(link.selector_id),
                    )
                }
            }
        }
    }
}
