package org.centraid.android.room

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.role
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomNoteFormat
import centraid.core.v1.RoomNoteKey
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.Surface
import org.centraid.android.kit.headerKeyPlate

internal data class NoteHistory(val undo: RoomNoteKey, val redo: RoomNoteKey, val press: (RoomNoteFormat) -> Unit)

/** Undo and Redo for the page's top bar, while the note is written in. */
internal val LocalNoteHistory = compositionLocalOf<MutableState<NoteHistory?>> { mutableStateOf(null) }

@Composable
internal fun NoteHistoryKeys(history: NoteHistory) {
    Row(Modifier.headerKeyPlate()) {
        for (key in listOf(history.undo, history.redo)) {
            val action = key.action ?: continue
            Box(
                Modifier
                    .size(KitGeometry.HEADER_KEY)
                    .clip(CircleShape)
                    .clickable(enabled = action.enabled, role = Role.Button) { history.press(key.format) }
                    .testTag(action.selector_id)
                    .clearAndSetSemantics {
                        contentDescription = action.label
                        role = Role.Button
                        if (!action.enabled) disabled()
                    },
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(action.icon, tint = Surface.ink.copy(alpha = if (action.enabled) 1f else 0.35f), size = 20.dp)
            }
        }
    }
}

/** Ctrl-Z, Ctrl-Shift-Z and Ctrl-Y ask the core, never the editor that has the keyboard. */
internal fun historyKey(event: KeyEvent, press: (RoomNoteFormat) -> Unit): Boolean {
    if (!event.isCtrlPressed || event.key != Key.Z && event.key != Key.Y) return false
    if (event.type == KeyEventType.KeyDown) {
        val back = event.key == Key.Z && !event.isShiftPressed
        press(if (back) RoomNoteFormat.ROOM_NOTE_FORMAT_UNDO else RoomNoteFormat.ROOM_NOTE_FORMAT_REDO)
    }
    return true
}
