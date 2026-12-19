package dev.centraid.android.kit

import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.unit.dp
import centraid.core.v1.Confirm
import centraid.core.v1.RoomConfirm
import centraid.core.v1.RoomConfirmClass
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.layout.Arrangement
import dev.centraid.android.theme.centraidColor

internal val sheetScrim: Color
    @Composable get() = centraidColor("sheetScrim")

/**
 * THE CONFIRM (K5): a [SheetRoom] carrying the machine's finished `Confirm`. The title names the
 * noun, the body is the one full sentence design/wording.md allows a destructive confirm, and the
 * one act is the primary. Dismissing is the grabber, the scrim or [cancelLabel]; each sends [onDismiss].
 */
@Composable
public fun ConfirmSheet(
    confirm: Confirm,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    cancelLabel: String = KitWords.CANCEL,
    confirmTag: String = "confirm-primary",
) {
    SheetRoom(title = "", onDismiss = onDismiss) {
        ConfirmBody(
            title = confirm.title,
            warning = confirm.warning,
            body = confirm.body,
            confirmLabel = confirm.confirm_label,
            confirmTag = confirmTag,
            cancelLabel = cancelLabel,
            cancelTag = "confirm-cancel",
            destructive = confirm.destructive,
            sideBySide = false,
            onConfirm = onConfirm,
            onCancel = onDismiss,
        )
    }
}

/** Current RoomConfirm renderer. The owning room (or RoomKind sheet) supplies modal hosting. */
@Composable
internal fun ConfirmSheet(
    confirm: RoomConfirm,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    showTitle: Boolean = true,
) {
    ConfirmBody(
        title = if (showTitle) confirm.title else "",
        warning = confirm.warning,
        body = confirm.body,
        confirmLabel = confirm.confirm_label,
        confirmTag = confirm.confirm_selector_id.ifEmpty { "confirm-primary" },
        cancelLabel = confirm.cancel_label,
        cancelTag = confirm.cancel_selector_id.ifEmpty { "confirm-cancel" },
        destructive = confirm.class_ != RoomConfirmClass.ROOM_CONFIRM_CLASS_UNSPECIFIED,
        sideBySide = confirm.class_ == RoomConfirmClass.ROOM_CONFIRM_CLASS_FILLED,
        onConfirm = { onTap(confirm.confirm_selector_id) },
        onCancel = { onTap(confirm.cancel_selector_id) },
        modifier = modifier,
    )
}

/**
 * THE ONE CONFIRM LAYOUT: the title (Section), the amber line for a photograph no backup device holds
 * whole (R4, #1209), the sentence, then the verb with its way out under it: outlined red when it destroys,
 * ink when it does not, and Cancel a bold word with no outline. A filled-red verb puts Cancel beside
 * it, each half the width (CalendarStopPhone, PeopleStopContacts).
 */
@Composable
private fun ConfirmBody(
    title: String,
    warning: String,
    body: String,
    confirmLabel: String,
    confirmTag: String,
    cancelLabel: String,
    cancelTag: String,
    destructive: Boolean,
    sideBySide: Boolean,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER).testTag("block-confirm"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (title.isNotEmpty()) KitText(title, KitType.Section, Surface.ink, Modifier.semantics { heading() })
        if (warning.isNotEmpty()) ConfirmWarning(warning)
        if (body.isNotEmpty()) KitText(body, KitType.Row, Surface.body)
        if (sideBySide) {
            ChoiceRow(Modifier.padding(top = 10.dp)) {
                OutlineButton(cancelLabel, Modifier.weight(1f), testTag = cancelTag, onPress = onCancel)
                FilledDestructiveKey(confirmLabel, confirmTag, Modifier.weight(1f), onConfirm)
            }
        } else {
            ChoiceStack(Modifier.padding(top = 10.dp)) {
                InkButton(label = confirmLabel, destructive = destructive, testTag = confirmTag, onPress = onConfirm)
                if (cancelLabel.isNotEmpty()) {
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 50.dp)
                            .clickable(role = Role.Button, onClick = onCancel)
                            .testTag(cancelTag),
                        contentAlignment = Alignment.Center,
                    ) {
                        KitText(cancelLabel, KitType.Key, Surface.ink)
                    }
                }
            }
        }
    }
}

@Composable
private fun ConfirmWarning(text: String, modifier: Modifier = Modifier) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(StateColor.Amber.text.copy(alpha = 0.12f))
            .padding(12.dp)
            .testTag("confirm-warning"),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        CentraidIcon("AlertCircle", StateColor.Amber.text, size = 18.dp)
        KitText(text, KitType.Row, StateColor.Amber.text, Modifier.weight(1f))
    }
}

@Composable
private fun FilledDestructiveKey(label: String, testTag: String, modifier: Modifier, onPress: () -> Unit) {
    Box(
        modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(percent = 50))
            .background(StateColor.Red.fill)
            .clickable(role = Role.Button, onClick = onPress)
            .padding(horizontal = 6.dp, vertical = 13.dp)
            .testTag(testTag),
        contentAlignment = Alignment.Center,
    ) {
        KitText(label, KitType.Key, Color.White)
    }
}

/**
 * ONE ROW OF A SHEET: an optional catalog mark, the label, an optional detail
 * under it. [destructive] draws the words in `net`. [selected] draws a check,
 * for a choice sheet.
 */
@Composable
public fun SheetRow(
    label: String,
    onTap: () -> Unit,
    modifier: Modifier = Modifier,
    iconKey: String? = null,
    detail: String = "",
    destructive: Boolean = false,
    selected: Boolean = false,
    tickFirst: Boolean = false,
    testTag: String = "sheet-row",
    enabled: Boolean = true,
    /** The hairline under the row; a group of rows leaves the last one without. */
    divider: Boolean = true,
    /** A colour dot in the mark's place (a label wears its colour); it replaces the tile. */
    dot: androidx.compose.ui.graphics.Color? = null,
    chevron: Boolean = false,
    /** A figure at the row's end, before the chevron. */
    value: String = "",
) {
    val ink = when {
        !enabled -> Surface.meta
        destructive -> StateColor.Red.text
        else -> Surface.ink
    }
    val line = Surface.sheetLine
    val accent = appAccent()
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 52.dp)
                .clickable(enabled = enabled, onClick = onTap)
                .padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp)
                .testTag(testTag)
                .clearAndSetSemantics {
                    contentDescription = listOf(label, detail, value).filter { it.isNotEmpty() }.joinToString(", ")
                    role = Role.Button
                    if (!enabled) disabled()
                    this.selected = selected
                },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (tickFirst) {
                Box(Modifier.padding(end = 12.dp).size(16.dp).clearAndSetSemantics { }) {
                    if (selected) CentraidIcon(iconKey = "Check", tint = Surface.ink, size = 16.dp)
                }
            }
            if (dot != null) {
                Box(Modifier.padding(end = 12.dp).size(32.dp), contentAlignment = Alignment.Center) {
                    Box(Modifier.size(10.dp).clip(CircleShape).background(dot))
                }
            } else if (iconKey != null) {
                // THE MARK IS A SMALL TILE in the app's fill with a white glyph; a destructive
                // row's is the state's red.
                KitTile(
                    iconKey,
                    Modifier.padding(end = 12.dp),
                    size = 32.dp,
                    fill = if (destructive) StateColor.Red.fill else null,
                )
            }
            Column(Modifier.weight(1f)) {
                KitText(label, KitType.Row, ink)
                if (detail.isNotEmpty()) KitText(detail, KitType.Meta, Surface.meta)
            }
            if (selected && !tickFirst) CentraidIcon(iconKey = "Check", tint = accent.text, size = 16.dp)
            if (value.isNotEmpty()) KitText(value, KitType.Row, Surface.meta, Modifier.padding(start = 8.dp, end = if (chevron) 6.dp else 0.dp))
            if (chevron) CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
        }
        if (divider) {
            Spacer(Modifier.padding(horizontal = KitGeometry.GUTTER).fillMaxWidth().height(KitGeometry.HAIRLINE).background(line))
        }
    }
}

/** One option of an [OptionSheet]. */
public data class SheetOption(
    val key: String,
    val label: String,
    val iconKey: String? = null,
    val detail: String = "",
    val selected: Boolean = false,
    val destructive: Boolean = false,
)

/**
 * A CHOICE IS A SHEET (#1015 D4: content pushes, choices sheet): a titled [SheetRoom] of
 * [SheetRow]s. Picking sends [onPick]; the machine closes it. **One surface** (#1173): the rows
 * stand on the sheet itself, grouped by hairlines with none under the last, with no card of their
 * own, and the sheet takes the height of its rows (it opens fully, never at a half detent).
 */
@Composable
public fun OptionSheet(
    title: String,
    options: List<SheetOption>,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
    status: String = "",
) {
    SheetRoom(title = title, onDismiss = onDismiss, status = status, expanded = true) {
        Column {
            options.forEachIndexed { index, option ->
                SheetRow(
                    label = option.label,
                    iconKey = option.iconKey,
                    detail = option.detail,
                    destructive = option.destructive,
                    selected = option.selected,
                    testTag = "sheet-option-${option.key}",
                    divider = index < options.lastIndex,
                    onTap = { onPick(option.key) },
                )
            }
        }
    }
}
