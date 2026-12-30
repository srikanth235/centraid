package org.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomPhotoSlid
import centraid.core.v1.RoomPhotoSlider
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.PhotoColours
import org.centraid.android.kit.PhotoPreviewPixels
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.hueColor
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle

private val LOOK_SIDE = 64.dp

/** One named value and its track. The number is the core's; the thumb is the finger's while it is down. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PhotoSliderCard(slider: RoomPhotoSlider, selector: String, onCanvas: (RoomCanvasEvent) -> Unit, modifier: Modifier = Modifier) {
    val least = slider.least.toFloat()
    val most = max(slider.most, slider.least + 1).toFloat()
    val rightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    fun send(value: Int, moving: Boolean) =
        onCanvas(RoomCanvasEvent(selector_id = selector, photo_slid = RoomPhotoSlid(value_ = value, moving = moving)))
    key(selector, slider.label) {
        var held by remember { mutableStateOf<Float?>(null) }
        var moving by remember { mutableStateOf(false) }
        LaunchedEffect(slider.value_) { if (!moving) held = null }
        val value = held ?: slider.value_.toFloat()
        Column(
            modifier
                .fillMaxWidth()
                .padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp)
                .kitCard()
                .padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 2.dp),
        ) {
            Row(Modifier.fillMaxWidth().clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                KitText(slider.label, KitType.Row, Surface.ink, Modifier.weight(1f))
                KitText(slider.value_label, KitType.Row, Surface.meta)
            }
            Slider(
                value = value,
                onValueChange = { next ->
                    val was = value.roundToInt()
                    moving = true
                    held = next
                    if (next.roundToInt() != was) send(next.roundToInt(), moving = true)
                },
                onValueChangeFinished = {
                    val last = (held ?: slider.value_.toFloat()).roundToInt()
                    moving = false
                    held = last.toFloat()
                    send(last, moving = false)
                },
                valueRange = least..most,
                interactionSource = remember { MutableInteractionSource() },
                thumb = {
                    Box(Modifier.size(28.dp).background(Surface.card, CircleShape).border(1.dp, Surface.border, CircleShape))
                },
                track = {
                    val fill = appAccent().fill
                    val rail = Surface.border
                    Canvas(Modifier.fillMaxWidth().height(4.dp)) {
                        fun at(level: Float): Offset {
                            val part = ((level - least) / (most - least)).coerceIn(0f, 1f)
                            return Offset(size.width * if (rightToLeft) 1 - part else part, size.height / 2)
                        }
                        drawLine(rail, at(least), at(most), size.height, StrokeCap.Round)
                        drawLine(fill, at(slider.neutral.toFloat()), at(value), size.height, StrokeCap.Round)
                    }
                },
                modifier = Modifier
                    .semantics {
                        contentDescription = slider.label
                        stateDescription = slider.value_label
                    }
                    .testTag(selector),
            )
        }
    }
}

/** The photo small, once in the colours of each choice. */
@Composable
internal fun PhotoLooksRow(choice: RoomChoice, pick: (String) -> Unit, modifier: Modifier = Modifier) {
    val resolver = LocalRoomPhotoContentResolver.current
    val media = LocalContext.current.contentResolver
    val thumb = choice.mark?.thumb
    val ref = thumb?.ref.orEmpty()
    val edge = with(LocalDensity.current) { (LOOK_SIDE * 1.5f).roundToPx() }
    var pixels by remember(resolver.scopeKey, ref) { mutableStateOf<PhotoPreviewPixels?>(null) }
    var looks by remember(resolver.scopeKey, ref) { mutableStateOf(emptyList<ImageBitmap>()) }
    LaunchedEffect(resolver.scopeKey, ref) {
        if (resolver.scopeKey.isEmpty() || !shouldResolvePhotoReference(ref)) return@LaunchedEffect
        pixels = resolver.resolveCovers(listOf(ref))[ref]?.let { PhotoPreviewPixels.load(media, it, edge) }
    }
    val colours = choice.options.map { it.colours }
    LaunchedEffect(pixels, colours) {
        val small = pixels ?: return@LaunchedEffect
        looks = withContext(Dispatchers.Default) { colours.map { small.coloured(PhotoColours.of(it)).asImageBitmap() } }
    }
    Row(
        modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .semantics { contentDescription = choice.label }
            .selectableGroup()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp)
            .testTag(choice.selector_id),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        choice.options.forEachIndexed { index, option ->
            LookTile(option, looks.getOrNull(index), thumb?.hue_key.orEmpty(), "${choice.selector_id}-${option.id}") { pick(option.id) }
        }
    }
}

@Composable
private fun LookTile(option: RoomOption, look: ImageBitmap?, hue: String, tag: String, onPick: () -> Unit) {
    Column(
        Modifier
            .widthIn(min = LOOK_SIDE)
            .selectable(selected = option.selected, role = Role.RadioButton, onClick = onPick)
            .semantics { contentDescription = option.label }
            .testTag(tag),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(Modifier.padding(4.dp).size(LOOK_SIDE), contentAlignment = Alignment.Center) {
            Box(Modifier.fillMaxSize().clip(RoundedCornerShape(12.dp)).background(hueColor(hue))) {
                if (look != null) Image(look, contentDescription = null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            }
            if (option.selected) Box(Modifier.requiredSize(LOOK_SIDE + 8.dp).border(2.dp, Surface.ink, RoundedCornerShape(16.dp)))
        }
        Text(
            option.label,
            style = kitTextStyle(KitType.Meta),
            fontWeight = if (option.selected) FontWeight.SemiBold else null,
            color = if (option.selected) Surface.ink else Surface.body,
            maxLines = 1,
            modifier = Modifier.clearAndSetSemantics {},
        )
    }
}
