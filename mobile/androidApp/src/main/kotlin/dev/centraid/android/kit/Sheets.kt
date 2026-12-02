package dev.centraid.android.kit

import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import dev.centraid.design.CentraidScale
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
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType

/**
 * THE CONFIRM (K5): a [SheetRoom] carrying the machine's finished `Confirm` —
 * the title names the noun, the body is the one full sentence design/wording.md § Wording
 * allows a destructive confirm, and the one act is the primary. Destructive
 * is the outlined `net` button. Dismissing is the grabber, the scrim or
 * [cancelLabel]; each sends [onDismiss].
 */
@Composable
public fun ConfirmSheet(
    confirm: Confirm,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    cancelLabel: String = KitWords.CANCEL,
    confirmTag: String = "confirm-primary",
) {
    SheetRoom(
        title = confirm.title,
        onDismiss = onDismiss,
        primary = SheetPrimary(
            label = confirm.confirm_label,
            destructive = confirm.destructive,
            testTag = confirmTag,
            onPress = onConfirm,
        ),
        // THE WAY OUT IS A TEXT KEY UNDER THE VERB (the Trash and Cancel-event boards): bold page
        // ink, no outline, the same 50 tall.
        outlines = listOf(
            SheetOutline(label = cancelLabel, testTag = "confirm-cancel", link = true, pageInk = true, onPress = onDismiss),
        ),
    ) {
        // R4 (#1209): one amber line above the body, for a photograph no backup device holds
        // whole. The member can still delete; nothing else about the confirm changes.
        if (confirm.warning.isNotEmpty()) {
            Text(
                confirm.warning,
                style = kitTextStyle(KitType.Row),
                color = StateColor.Amber.text,
                modifier = Modifier
                    .padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp)
                    .testTag("confirm-warning"),
            )
        }
        if (confirm.body.isNotEmpty()) {
            Text(
                confirm.body,
                style = kitTextStyle(KitType.Row),
                color = Surface.body,
                modifier = Modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp),
            )
        }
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
    Column(
        modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp),
        verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(10.dp),
    ) {
        if (showTitle && confirm.title.isNotEmpty()) {
            KitText(confirm.title, KitType.Section, Surface.ink, Modifier.semantics { heading() })
        }
        if (confirm.warning.isNotEmpty()) {
            KitText(confirm.warning, KitType.Row, StateColor.Amber.text, Modifier.testTag("confirm-warning"))
        }
        if (confirm.body.isNotEmpty()) KitText(confirm.body, KitType.Row, Surface.body)
        ChoiceStack(Modifier.padding(top = 6.dp)) {
            InkButton(
                label = confirm.confirm_label,
                destructive = confirm.class_ == RoomConfirmClass.ROOM_CONFIRM_CLASS_OUTLINED,
                testTag = confirm.confirm_selector_id.ifEmpty { "confirm-primary" },
                onPress = { onTap(confirm.confirm_selector_id) },
            )
            if (confirm.cancel_label.isNotEmpty()) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .clickable { onTap(confirm.cancel_selector_id) }
                        .testTag(confirm.cancel_selector_id.ifEmpty { "confirm-cancel" })
                        .semantics { role = Role.Button },
                    contentAlignment = Alignment.Center,
                ) {
                    KitText(confirm.cancel_label, KitType.Row, Surface.ink)
                }
            }
        }
    }
}

/**
 * A REFUSAL TOLD IN A SHEET, NOT A DIALOG (design/behaviour.md § Controls):
 * the act that was refused as the title, the sentence saying what happened and
 * what to do, and one way out, the outline [doneLabel]. The grabber, the scrim
 * and back are the same as Done.
 */
@Composable
public fun NoticeSheet(
    title: String,
    sentence: String,
    doneLabel: String,
    onDone: () -> Unit,
) {
    SheetRoom(
        title = title,
        onDismiss = onDone,
        outlines = listOf(SheetOutline(label = doneLabel, testTag = "notice-done", onPress = onDone)),
    ) {
        Text(
            sentence,
            style = kitTextStyle(KitType.Row),
            color = Surface.body,
            modifier = Modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp),
        )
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
    testTag: String = "sheet-row",
    enabled: Boolean = true,
    /** The hairline under the row; a group of rows leaves the last one without. */
    divider: Boolean = true,
    /** A colour dot in the mark's place (a label wears its colour); it replaces the tile. */
    dot: androidx.compose.ui.graphics.Color? = null,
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
                    contentDescription = if (detail.isEmpty()) label else "$label, $detail"
                    role = Role.Button
                    if (!enabled) disabled()
                    this.selected = selected
                },
            verticalAlignment = Alignment.CenterVertically,
        ) {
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
            if (selected) CentraidIcon(iconKey = "Check", tint = accent.text, size = 16.dp)
        }
        if (divider) {
            Spacer(Modifier.padding(start = if (iconKey != null || dot != null) KitGeometry.GUTTER + 44.dp else KitGeometry.GUTTER).fillMaxWidth().height(KitGeometry.HAIRLINE).background(line))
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
