package org.centraid.android.room

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import centraid.core.v1.RoomAutosavePhase
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomInlineText
import kotlinx.coroutines.delay
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberLargestText

/** An editing session keeps the selector that opened it. Blur and Done may arrive together. */
internal class InlineEditing {
    class Session(val fieldId: String, val type: KitType, val commit: () -> Unit) {
        var edit by mutableLongStateOf(0L)
        var sawKeyboard = false
    }

    var active by mutableStateOf<Session?>(null)
        private set

    fun begin(session: Session) {
        finish()
        active = session
    }

    fun finish(session: Session? = active) {
        if (session == null || active !== session) return
        active = null
        session.commit()
    }

    fun forget(session: Session) {
        if (active === session) active = null
    }
}

internal val LocalInlineEditing = compositionLocalOf<InlineEditing?> { null }

@Composable
internal fun Modifier.finishOnBlankTap(editing: InlineEditing): Modifier {
    val current = editing.active ?: return this
    return pointerInput(current) {
        detectTapGestures { editing.finish(current) }
    }
}

/** Align a wrapped title's first line with the centre of the single-line editor and its controls. */
private fun Modifier.alignTitle() = layout { measurable, constraints ->
    val child = measurable.measure(constraints)
    val firstLine = child.height - (child[LastBaseline] - child[FirstBaseline])
    val inset = ((48.dp.roundToPx() - firstLine) / 2).coerceAtLeast(0)
    layout(child.width, child.height + inset) { child.placeRelative(0, inset) }
}

/** The same editor owns the title, body, a one-line value, and an empty Add row. */
@Composable
internal fun RoomInlineEditor(
    edit: RoomInlineText,
    display: String,
    type: KitType,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    align: TextAlign = TextAlign.Start,
    isTitle: Boolean = false,
    inCard: Boolean = false,
    label: String = "",
) {
    val field = edit.field_ ?: return
    val text = field.text ?: return
    val editing = LocalInlineEditing.current ?: remember { InlineEditing() }
    val current = editing.active?.takeIf { it.fieldId == field.selector_id }
    val dispatch by rememberUpdatedState(onTap)
    var statusHeight by remember(current) { mutableIntStateOf(0) }
    val inline = inCard && label.isNotEmpty() && !rememberLargestText()
    val words = if (edit.autosave?.notSaved() == true || field.error.isNotEmpty()) text.value_ else display
    val empty = words.isEmpty()
    val action = if (current == null) {
        Modifier.clickable(role = Role.Button, onClickLabel = field.label.takeIf { it.isNotEmpty() }) {
            editing.begin(InlineEditing.Session(field.selector_id, type) { dispatch(edit.finish_selector_id) })
        }.testTag(field.selector_id)
    } else Modifier
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            Modifier
                .then(if (inCard || current != null) Modifier.fillMaxWidth() else Modifier)
                .widthIn(min = 48.dp)
                .heightIn(min = 48.dp)
                .then(action)
                // Keep TalkBack on this row when the clickable label becomes an editable child.
                .semantics(mergeDescendants = true) { if (isTitle) heading() }
                .then(if (inCard) Modifier.padding(horizontal = KitGeometry.CARD_INSET, vertical = 8.dp) else Modifier),
            verticalAlignment = if (isTitle && current == null) Alignment.Top else Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (inline) KitText(label, KitType.Row, Surface.ink)
            Column(
                if (inline) Modifier.weight(1f) else Modifier,
                horizontalAlignment = if (inline) Alignment.End else Alignment.Start,
            ) {
                if (label.isNotEmpty() && !inline) KitText(label, KitType.Meta, Surface.meta)
                if (current == null) {
                    KitText(
                        words.ifEmpty { field.hint.ifEmpty { field.label } },
                        type,
                        if (empty && !inCard) Surface.meta else Surface.ink,
                        modifier = if (isTitle) Modifier.alignTitle() else Modifier,
                        textAlign = if (inline) TextAlign.End else align,
                    )
                } else {
                    DisposableEffect(current) { onDispose { editing.forget(current) } }
                    BackHandler { editing.finish(current) }
                    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { editing.finish(current) }
                    val seq = current.edit
                    val refused = edit.autosave?.notSaved() == true
                    // A picked mention replaces words in core without another native keystroke.
                    val pending = seq > text.accepted_seq || edit.autosave?.phase == RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_DIRTY
                    LaunchedEffect(current, seq, text.rev, edit.autosave_selector_id, pending, refused) {
                        if (pending && !refused && edit.autosave_selector_id.isNotEmpty()) {
                            delay(400)
                            if (editing.active === current && seq == current.edit) dispatch(edit.autosave_selector_id)
                        }
                    }
                    CompositionLocalProvider(LocalFlatFields provides true, LocalLabelHidden provides true) {
                        RoomTextField(
                            field = field.copy(focused = true),
                            text = text,
                            onTap = onTap,
                            onChange = { change ->
                                current.edit = change.seq
                                onChange(change)
                            },
                            // Keep feedback and Try again above the IME along with the active text.
                            bringIntoViewBottomInset = if (statusHeight == 0) 0.dp else {
                                with(LocalDensity.current) { statusHeight.toDp() } + if (inCard) 12.dp else 4.dp
                            },
                            editingSession = current,
                            finish = { editing.finish(current) },
                        )
                    }
                }
            }
        }
        // A late acknowledgement describes older words. Never label a newer local draft as saved.
        edit.autosave?.takeIf { (current?.edit ?: 0L) <= text.accepted_seq }?.let { status ->
            RoomAutosaveBar(
                autosave = status,
                onTap = onTap,
                modifier = Modifier
                    .then(if (inCard) Modifier.padding(horizontal = KitGeometry.CARD_INSET) else Modifier)
                    .onSizeChanged { statusHeight = it.height },
            )
        }
    }
}
