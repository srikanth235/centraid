package org.centraid.android.room

import android.view.InputDevice
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.CourtyardMark
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomExplicitSave
import org.centraid.android.kit.CourtyardMarkView
import org.centraid.android.kit.IconKey
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.filledClickable
import org.centraid.android.kit.rememberLargestText

/** The room draws its explicit save in [RoomSheetHeader], so the form leaves its own bar out. */
internal val LocalSaveInHeader = compositionLocalOf { false }

internal data class EditorRelease(val time: Long, val position: Offset)
internal val LocalEditorRelease = compositionLocalOf<MutableState<EditorRelease?>?> { null }

/** An editor can close between two taps, leaving Add or Edit under the same finger. */
@Composable
internal fun Modifier.editorTouch(saving: Boolean): Modifier {
    val last = LocalEditorRelease.current ?: return this
    return pointerInput(last, saving) {
        awaitEachGesture {
            val down = awaitFirstDown(pass = PointerEventPass.Initial)
            val saved = last.value
            last.value = null
            val event = currentEvent.motionEvent ?: return@awaitEachGesture
            if (down.type != PointerType.Touch &&
                !(down.type == PointerType.Unknown && event.isFromSource(InputDevice.SOURCE_TOUCHSCREEN))
            ) return@awaitEachGesture
            if (saving) {
                val up = waitForUpOrCancellation(PointerEventPass.Initial) ?: return@awaitEachGesture
                val release = currentEvent.motionEvent ?: return@awaitEachGesture
                last.value = EditorRelease(up.uptimeMillis, Offset(release.rawX, release.rawY))
            } else if (saved != null &&
                down.uptimeMillis - saved.time in 0..viewConfiguration.doubleTapTimeoutMillis &&
                (Offset(event.rawX, event.rawY) - saved.position).getDistance() <= viewConfiguration.touchSlop
            ) {
                down.consume()
            }
        }
    }
}

/** The explicit save of the first form among these blocks (or inside their sections). */
internal fun explicitSaveOf(blocks: List<RoomBlock>): RoomExplicitSave? {
    for (block in blocks) {
        block.form?.explicit?.let { return it }
        block.section?.let { section -> explicitSaveOf(section.blocks)?.let { return it } }
    }
    return null
}

/**
 * The header of a sheet that holds a form or a list (`PartHeader` `sheet`): X, the title, and Save where
 * there is one. It sits outside the scroll, so the keyboard never covers the way out.
 */
@Composable
internal fun RoomSheetHeader(
    title: String,
    save: RoomExplicitSave,
    cancelFallback: String,
    onTap: (String) -> Unit,
    mark: CourtyardMark? = null,
) {
    val cancel = if (save.saved_label.isNotEmpty()) "" else save.cancel_selector_id.ifEmpty { cancelFallback }
    val ink = appAccent("")
    // At the largest text sizes the title takes its own line above the keys.
    val largest = rememberLargestText()
    if (largest) {
        Headline(title, mark, Modifier.padding(horizontal = KitGeometry.GUTTER))
    }
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .testTag("room-sheet-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(Modifier.widthIn(min = 76.dp)) {
            if (save.saved_label.isNotEmpty()) {
                KitText(save.saved_label, KitType.Meta, Surface.meta, Modifier.testTag("form-saved"), maxLines = 1)
            } else if (cancel.isNotEmpty()) {
                IconKey(
                    iconKey = "X",
                    label = save.cancel_label.ifEmpty { KitWords.DISMISS },
                    testTag = cancel,
                    onPress = { onTap(cancel) },
                )
            }
        }
        if (largest) {
            Spacer(Modifier.weight(1f))
        } else {
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                Headline(title, mark, maxLines = 2)
            }
        }
        Box(Modifier.widthIn(min = 76.dp), contentAlignment = Alignment.CenterEnd) {
            if (save.save_label.isNotEmpty()) {
                val shape = RoundedCornerShape(percent = 50)
                val touch = if (save.save_enabled && LocalSaveInHeader.current) Modifier.editorTouch(saving = true) else Modifier
                Box(
                    touch
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .clip(shape)
                        .background(if (save.save_enabled) ink.fill else Surface.fill)
                        .filledClickable(enabled = save.save_enabled) { onTap(save.save_selector_id) }
                        .padding(horizontal = 18.dp)
                        .testTag(save.save_selector_id.ifEmpty { "form-save" })
                        .clearAndSetSemantics {
                            contentDescription = save.save_label
                            role = Role.Button
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    KitText(
                        save.save_label,
                        KitType.Key,
                        if (save.save_enabled) ink.onFill else Surface.meta,
                        maxLines = 1,
                    )
                }
            } else {
                Spacer(Modifier)
            }
        }
    }
}

@Composable
private fun Headline(title: String, mark: CourtyardMark?, modifier: Modifier = Modifier, maxLines: Int = Int.MAX_VALUE) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (mark != null) CourtyardMarkView(mark, size = 32.dp)
        KitText(title, KitType.SheetTitle, Surface.ink, Modifier.semantics { heading() }, maxLines = maxLines)
    }
}
