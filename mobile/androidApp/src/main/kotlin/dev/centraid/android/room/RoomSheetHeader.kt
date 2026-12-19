package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomKey
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.android.kit.IconKey
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.KitWords
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent

/** The room draws its explicit save in [RoomSheetHeader], so the form leaves its own bar out. */
internal val LocalSaveInHeader = compositionLocalOf { false }

/** The explicit save of the first form among these blocks (or inside their sections). */
internal fun explicitSaveOf(blocks: List<RoomBlock>): RoomExplicitSave? {
    for (block in blocks) {
        block.form?.explicit?.let { return it }
        block.section?.let { section -> explicitSaveOf(section.blocks)?.let { return it } }
    }
    return null
}

/**
 * An explicit-save form's header (`PartHeader` `sheet`): X to cancel, the title, Save. It sits above the
 * form, outside its scroll, so the keyboard never covers the way out.
 */
@Composable
internal fun RoomSheetHeader(
    title: String,
    save: RoomExplicitSave,
    cancelFallback: String,
    onTap: (String) -> Unit,
) {
    val cancel = if (save.saved_label.isNotEmpty()) "" else save.cancel_selector_id.ifEmpty { cancelFallback }
    val ink = appAccent("")
    // At the largest text sizes the title takes its own line above the keys.
    val largest = rememberLargestText()
    if (largest) {
        KitText(title, KitType.SheetTitle, Surface.ink, Modifier.padding(horizontal = KitGeometry.GUTTER).semantics { heading() })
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
                KitText(title, KitType.SheetTitle, Surface.ink, Modifier.semantics { heading() }, maxLines = 1)
            }
        }
        Box(Modifier.widthIn(min = 76.dp), contentAlignment = Alignment.CenterEnd) {
            if (save.save_label.isNotEmpty()) {
                val shape = RoundedCornerShape(percent = 50)
                Box(
                    Modifier
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .clip(shape)
                        .background(if (save.save_enabled) ink.fill else Surface.fill)
                        .clickable(enabled = save.save_enabled) { onTap(save.save_selector_id) }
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

/** A sheet whose title sits left of a small mark, with the dismiss key at the right (Your courtyard). */
@Composable
internal fun RoomSheetMarkHeader(
    title: String,
    mark: centraid.core.v1.CourtyardMark,
    dismiss: String,
    dismissLabel: String,
    onTap: (String) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .testTag("room-sheet-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        dev.centraid.android.kit.CourtyardMarkView(mark, size = 40.dp)
        KitText(title, KitType.SheetTitle, Surface.ink, Modifier.weight(1f).semantics { heading() })
        IconKey(
            iconKey = "X",
            label = dismissLabel.ifEmpty { KitWords.DISMISS },
            testTag = dismiss,
            onPress = { onTap(dismiss) },
        )
    }
}

/** A sheet whose keys are its own (Details): back, the title, then the keys, as `AndroidDetails` draws them. */
@Composable
internal fun RoomKeyedSheetHeader(
    title: String,
    backLabel: String,
    backSelector: String,
    keys: List<RoomKey>,
    onTap: (String) -> Unit,
) {
    val largest = rememberLargestText()
    if (largest) {
        KitText(title, KitType.SheetTitle, Surface.ink, Modifier.padding(horizontal = KitGeometry.GUTTER).semantics { heading() })
    }
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .testTag("room-sheet-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        IconKey(
            iconKey = "ChevronLeft",
            label = backLabel.ifEmpty { KitWords.DISMISS },
            testTag = backSelector,
            onPress = { onTap(backSelector) },
        )
        if (largest) {
            Spacer(Modifier.weight(1f))
        } else {
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                KitText(title, KitType.SheetTitle, Surface.ink, Modifier.semantics { heading() }, maxLines = 1)
            }
        }
        keys.forEach { RoomKeyButton(it, onTap) }
    }
}
