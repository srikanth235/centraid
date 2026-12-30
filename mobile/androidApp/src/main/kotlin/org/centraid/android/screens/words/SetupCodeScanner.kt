package org.centraid.android.screens.words

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import centraid.core.v1.ShellScanCode
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface

/** THE PAGE OVER THE CAMERA THAT READS A ONE-TIME CODE'S KEY (`LockerScanCode.dc.html`). */
@Composable
internal fun SetupCodeScanner(
    words: ShellScanCode,
    camera: Boolean,
    onRead: (String) -> Unit,
    onPicture: () -> Unit,
    onType: () -> Unit,
    onClose: () -> Unit,
) {
    var hasLight by remember { mutableStateOf(false) }
    var lit by remember { mutableStateOf(false) }
    var aim by remember { mutableStateOf(Rect.Zero) }
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize().background(Color.Black).testTag("setup-scan")) {
            if (camera) {
                CameraPreview(onRead, light = lit, onHasLight = { hasLight = it })
                Shade(aim)
            }
            Column(Modifier.fillMaxSize().safeDrawingPadding().padding(vertical = 8.dp)) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
                    RoundKey("X", words.close_label, "setup-scan/close", onPress = onClose)
                    Spacer(Modifier.weight(1f))
                    if (hasLight) {
                        RoundKey("Torch", words.light_label, "setup-scan/light", chosen = lit) { lit = !lit }
                    }
                }
                Column(
                    Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(24.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    if (camera) {
                        Corners(
                            Modifier
                                .padding(bottom = 26.dp)
                                .size(260.dp)
                                .onGloballyPositioned { aim = it.boundsInRoot() },
                        )
                    }
                    KitText(
                        words.title,
                        KitType.Section,
                        Color.White,
                        Modifier.semantics { heading() },
                        textAlign = TextAlign.Center,
                    )
                    KitText(words.body, KitType.Row, Color.White, textAlign = TextAlign.Center)
                }
                Column(
                    Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    if (words.picture_label.isNotEmpty()) {
                        Choice(
                            words.picture_label,
                            Surface.ink,
                            "setup-scan/picture",
                            Modifier.background(Surface.card),
                            onPicture,
                        )
                    }
                    Choice(
                        words.type_label,
                        Color.White,
                        "setup-scan/type",
                        Modifier.background(Color.Black.copy(alpha = 0.35f)).border(1.dp, Color.White, CircleShape),
                        onType,
                    )
                }
            }
        }
    }
}

@Composable
private fun RoundKey(icon: String, label: String, tag: String, chosen: Boolean = false, onPress: () -> Unit) {
    Box(
        Modifier
            .size(48.dp)
            .clip(CircleShape)
            .background(Surface.card)
            .clickable(role = Role.Button, onClick = onPress)
            .testTag(tag)
            .semantics {
                contentDescription = label
                if (chosen) selected = true
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = icon, tint = Surface.ink, size = 19.dp)
    }
}

@Composable
private fun Choice(label: String, ink: Color, tag: String, look: Modifier, onPress: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 50.dp)
            .clip(CircleShape)
            .then(look)
            .clickable(role = Role.Button, onClick = onPress)
            .padding(horizontal = 20.dp, vertical = 12.dp)
            .testTag(tag),
        contentAlignment = Alignment.Center,
    ) {
        KitText(label, KitType.Key, ink, textAlign = TextAlign.Center)
    }
}

/** What is around the square is dark enough to read white words on: a code is most often on a bright screen. */
@Composable
private fun Shade(aim: Rect) {
    Canvas(Modifier.fillMaxSize().clearAndSetSemantics { }) {
        val hole = Path().apply { addRoundRect(RoundRect(aim, CornerRadius(18.dp.toPx()))) }
        clipPath(hole, ClipOp.Difference) { drawRect(Color.Black.copy(alpha = 0.6f)) }
    }
}

@Composable
private fun Corners(modifier: Modifier) {
    Canvas(modifier.clearAndSetSemantics { }) {
        val arm = 34.dp.toPx()
        val round = 18.dp.toPx()
        val path = Path()
        for (corner in listOf(Offset.Zero, Offset(size.width, 0f), Offset(0f, size.height), Offset(size.width, size.height))) {
            val across = if (corner.x == 0f) 1f else -1f
            val down = if (corner.y == 0f) 1f else -1f
            path.moveTo(corner.x + across * arm, corner.y)
            path.lineTo(corner.x + across * round, corner.y)
            path.quadraticTo(corner.x, corner.y, corner.x, corner.y + down * round)
            path.lineTo(corner.x, corner.y + down * arm)
        }
        drawPath(path, Color.White, style = Stroke(4.dp.toPx(), cap = StrokeCap.Round))
    }
}
