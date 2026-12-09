package dev.centraid.android.room

import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomPhotoCamera
import centraid.core.v1.RoomPhotoViewer
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.kitBorderedCard
import dev.centraid.android.kit.kitTextStyle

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
                    maxLines = 1,
                    modifier = Modifier.weight(1f).testTag("photo-viewer-when"),
                )
                info.adjust?.let { adjust ->
                    Text(
                        adjust.label,
                        style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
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
            .kitBorderedCard()
            .padding(14.dp)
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
                    style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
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
