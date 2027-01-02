package org.centraid.android.room


import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomNotice
import centraid.core.v1.RoomTags
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.CourtyardMarkView
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitBorderedCard
import org.centraid.android.kit.kitTextStyle

private val TagTarget = 48.dp
private val TagHeight = 32.dp
private val TagEdge = (TagTarget - TagHeight) / 2
private val RemoveSlot = 24.dp
private val TagInset = (TagTarget - RemoveSlot) / 2

/** An item's tags as chips, then a dashed "Add a tag" chip, wrapping onto as many lines as they need. */
@Composable
internal fun RoomTagsBlock(
    tags: RoomTags,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    inset: Boolean = true,
    onCard: Boolean = false,
) {
    val reveal = remember { BringIntoViewRequester() }
    val imeBottom = WindowInsets.ime.getBottom(LocalDensity.current)
    val openList = tags.input?.text?.suggest?.takeIf { suggestionListOpen(it) }
    LaunchedEffect(openList != null, openList?.candidates?.size, imeBottom) {
        if (openList != null) {
            androidx.compose.runtime.withFrameNanos { }
            reveal.bringIntoView()
        }
    }
    Column(
        modifier
            .bringIntoViewRequester(reveal)
            .fillMaxWidth()
            .padding(horizontal = if (inset) KitGeometry.GUTTER else 0.dp, vertical = if (onCard) 0.dp else 4.dp)
            .semantics { contentDescription = tags.a11y_label }
            .testTag(tags.selector_id.ifEmpty { "block-tags" }),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        var listPressed by remember { mutableStateOf(false) }
        TagChipRow(tags, onTap, onChange, onCard, listPressed)
        val input = tags.input
        val suggest = input?.text?.suggest
        if (input != null && suggest != null && suggestionListOpen(suggest)) {
            KitSuggestionList(
                suggest = suggest,
                tagPrefix = "${input.selector_id}-suggest",
                onTap = onTap,
                modifier = Modifier.pointerInput(Unit) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                        listPressed = true
                        waitForUpOrCancellation(pass = PointerEventPass.Initial)
                        listPressed = false
                    }
                },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TagChipRow(tags: RoomTags, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit, onCard: Boolean, listPressed: Boolean) {
    // Removable tags already leave space between capsules inside their touch targets.
    val gap = if (tags.chips.all { it.remove_selector_id.isNotEmpty() }) 0.dp else 4.dp
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(gap),
        verticalArrangement = Arrangement.spacedBy(gap),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        tags.chips.forEach { chip -> TagChip(chip, onTap, onCard) }
        val input = tags.input
        if (input != null && input.text != null) {
            var hadFocus by remember { mutableStateOf(false) }
            val pressed by rememberUpdatedState(listPressed)
            Box(
                Modifier
                    .width(168.dp)
                    .onFocusChanged { state ->
                        if (state.hasFocus) {
                            hadFocus = true
                        } else if (hadFocus && !pressed && tags.close_selector_id.isNotEmpty()) {
                            hadFocus = false
                            onTap(tags.close_selector_id)
                        }
                    }
                    .padding(vertical = 8.dp)
                    .testTag("tag-field-input"),
            ) {
                CompositionLocalProvider(LocalBareField provides true) {
                    RoomFieldView(input, onTap, onChange)
                }
            }
        }
        val add = tags.add
        if (add != null && add.label.isNotEmpty()) {
            val shape = RoundedCornerShape(percent = 50)
            val press = rememberInsetPress()
            val edge = Surface.border
            Row(
                Modifier
                    .sizeIn(minWidth = TagTarget, minHeight = TagTarget)
                    .then(press.button(add.enabled) { onTap(add.selector_id) })
                    .testTag(add.selector_id)
                    .padding(vertical = TagEdge)
                    .then(press.face(shape))
                    .drawBehind {
                        val stroke = 1.dp.toPx()
                        drawRoundRect(
                            color = edge,
                            topLeft = Offset(stroke / 2, stroke / 2),
                            size = Size(size.width - stroke, size.height - stroke),
                            cornerRadius = CornerRadius(size.height / 2),
                            style = Stroke(width = stroke, pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 3.dp.toPx()))),
                        )
                    }
                    .padding(horizontal = 8.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                CentraidIcon("Plus", tint = Surface.meta, size = 12.dp)
                KitText(add.label, KitType.Meta, Surface.meta)
            }
        }
    }
}

@Composable
internal fun TagChip(chip: RoomChip, onTap: (String) -> Unit, onCard: Boolean = false) {
    val shape = RoundedCornerShape(TagHeight / 2)
    val removable = chip.remove_selector_id.isNotEmpty()
    val actionable = removable || chip.selector_id.isNotEmpty()
    val press = if (actionable) rememberInsetPress() else null
    val edge = if (actionable) TagEdge else 0.dp
    val inset = if (removable) TagInset else 0.dp
    Box(Modifier.clip(shape)) {
        Box(
            Modifier
                .matchParentSize()
                .padding(top = edge, bottom = edge, end = inset)
                .then(if (onCard) Modifier.clip(shape).background(Surface.fill) else Modifier.kitBorderedCard(shape))
                .then(press?.face(shape) ?: Modifier),
        )
        Row(Modifier.heightIn(min = TagHeight), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier
                    .weight(1f, fill = false)
                    .then(
                        if (chip.selector_id.isEmpty() || press == null) {
                            Modifier
                        } else {
                            Modifier
                                .sizeIn(minWidth = TagTarget, minHeight = TagTarget)
                                .then(press.button { onTap(chip.selector_id) })
                                .testTag(chip.selector_id)
                        },
                    )
                    .padding(start = if (removable) inset else 8.dp, end = if (removable) 0.dp else 8.dp)
                    .padding(vertical = edge + 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp, if (removable) Alignment.End else Alignment.CenterHorizontally),
            ) {
                if (chip.icon.isNotEmpty()) CentraidIcon(chip.icon, tint = if (removable) Surface.ink else Surface.meta, size = if (removable) 15.dp else 12.dp)
                Text(
                    chip.label,
                    style = kitTextStyle(KitType.Meta),
                    color = if (chip.icon.isEmpty() || removable) Surface.ink else Surface.meta,
                )
            }
            if (removable && press != null) {
                Box(
                    Modifier
                        .size(TagTarget)
                        .then(press.button { onTap(chip.remove_selector_id) })
                        .semantics { contentDescription = chip.remove_label.ifEmpty { KitWords.removeChip(chip.label) } }
                        .testTag(chip.remove_selector_id)
                        // Only the glyph occupies the leading half. Both actions keep their full width.
                        .padding(end = TagTarget - RemoveSlot),
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon("X", tint = Surface.meta, size = 12.dp)
                }
            }
        }
    }
}

/** A notification as the phone shows it: Centraid's icon, the source line, the bold title and the body. */
@Composable
internal fun RoomNoticeBlock(notice: RoomNotice, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(18.dp)
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = blockMargin(), vertical = 6.dp)
            .kitBorderedCard(shape)
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 14.dp)
            .semantics(mergeDescendants = true) {}
            .testTag(notice.selector_id.ifEmpty { "block-notice" }),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            Modifier.size(36.dp).clip(RoundedCornerShape(9.dp)).background(Surface.fill),
            contentAlignment = Alignment.Center,
        ) {
            CourtyardMarkView(mark = null, size = 24.dp)
        }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (notice.source.isNotEmpty()) KitText(notice.source, KitType.Meta, Surface.meta)
            Text(
                notice.title,
                style = kitTextStyle(KitType.Key),
                color = Surface.ink,
            )
            if (notice.body.isNotEmpty()) KitText(notice.body, KitType.Row, Surface.body)
        }
    }
}
