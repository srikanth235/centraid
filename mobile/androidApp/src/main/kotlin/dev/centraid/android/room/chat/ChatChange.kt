package dev.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatChangeField
import centraid.core.v1.RoomChatChangeState
import centraid.core.v1.RoomChatChangeStep
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.rememberLargestText

internal fun changeSettled(state: RoomChatChangeState): Boolean =
    state != RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_PROPOSED &&
        state != RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_NEEDS_INPUT

/** A proposal is a card; once settled each step is one receipt line, and several share one card. */
@Composable
internal fun ChatChangeView(change: RoomChatChange, onTap: (String) -> Unit) {
    if (!changeSettled(change.state)) {
        ChatProposal(change, onTap)
        return
    }
    val lines: @Composable () -> Unit = {
        change.steps.forEach { ChatReceipt(it, change.state, onTap) }
        if (change.note.isNotEmpty()) Text(change.note, color = Surface.meta, fontSize = 13.sp)
    }
    if (change.steps.size > 1) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(Surface.card)
                .border(1.dp, Surface.border, RoundedCornerShape(18.dp)).padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (change.heading.isNotEmpty()) Text(change.heading, color = Surface.meta, fontSize = 13.sp)
            lines()
        }
    } else {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) { lines() }
    }
}

@Composable
private fun ChatReceipt(step: RoomChatChangeStep, state: RoomChatChangeState, onTap: (String) -> Unit) {
    val (icon, tint) = when (state) {
        RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_DONE -> "Check" to StateColor.Green.text
        RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_NOT_DONE -> "AlertCircle" to StateColor.Red.text
        RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_UNDONE -> "Reset" to Surface.meta
        else -> "X" to Surface.meta
    }
    Row(Modifier.fillMaxWidth().testTag("chat-receipt"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_DONE) {
            Box(Modifier.size(20.dp).clip(CircleShape).background(StateColor.Green.fill), contentAlignment = Alignment.Center) {
                CentraidIcon(iconKey = "Check", tint = Color.White, size = 12.dp)
            }
        } else {
            CentraidIcon(iconKey = icon, tint = tint, size = 18.dp)
        }
        Column(Modifier.weight(1f)) {
            Text(
                androidx.compose.ui.text.buildAnnotatedString {
                    val said = step.receipt.ifEmpty { step.title }
                    pushStyle(androidx.compose.ui.text.SpanStyle(fontWeight = FontWeight.SemiBold, color = Surface.ink))
                    append(said)
                    pop()
                    if (step.receipt.isNotEmpty() && step.title.isNotEmpty()) {
                        append(" ")
                        pushStyle(androidx.compose.ui.text.SpanStyle(color = Surface.meta))
                        append(step.title)
                        pop()
                    }
                },
                fontSize = 15.sp,
                lineHeight = 21.sp,
            )
            if (step.note.isNotEmpty()) Text(step.note, color = StateColor.Red.text, fontSize = 13.sp, lineHeight = 18.sp)
        }
        step.undo?.let { undo ->
            Box(
                Modifier
                    .heightIn(min = CHAT_TARGET)
                    .clickable(enabled = undo.enabled, role = Role.Button) { onTap(undo.selector_id) }
                    .testTag(undo.selector_id),
                contentAlignment = Alignment.Center,
            ) { Text(undo.label, color = Surface.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
        }
    }
}

@Composable
private fun ChatProposal(change: RoomChatChange, onTap: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(Surface.card)
            .border(1.dp, Surface.border, RoundedCornerShape(18.dp)).padding(14.dp).testTag("chat-proposal"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (change.heading.isNotEmpty()) Text(change.heading, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp)
        change.steps.forEach { step ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(22.dp).border(1.6.dp, Surface.meta, CircleShape))
                Column(Modifier.weight(1f)) {
                    Text(step.title, color = Surface.ink, fontSize = 16.sp, lineHeight = 22.sp, fontWeight = FontWeight.SemiBold)
                    if (step.meta.isNotEmpty()) Text(step.meta, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp)
                    if (step.changes.isNotEmpty()) Text(step.changes, color = Surface.ink, fontSize = 14.sp)
                }
            }
        }
        if (change.fields.isNotEmpty()) ChatChangeFields(change.fields, onTap)
        if (change.remaining.isNotEmpty()) Text(change.remaining, color = Surface.meta, fontSize = 13.sp)
        if (change.actions.isNotEmpty()) ChatProposalActions(change, onTap)
        if (change.note.isNotEmpty()) Text(change.note, color = Surface.meta, fontSize = 13.sp)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatProposalActions(change: RoomChatChange, onTap: (String) -> Unit) {
    val last = change.actions.lastIndex
    val key: @Composable (Int, RoomAction, Modifier) -> Unit = { index, action, modifier ->
        ProposalKey(action, primary = index == 0, quiet = index == last && last > 0, destructive = change.destructive, onTap, modifier)
    }
    if (rememberLargestText()) {
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) { change.actions.forEachIndexed { index, action -> key(index, action, Modifier) } }
    } else {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            change.actions.forEachIndexed { index, action ->
                key(index, action, if (index == last && last > 0) Modifier else Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun ProposalKey(
    action: RoomAction,
    primary: Boolean,
    quiet: Boolean,
    destructive: Boolean,
    onTap: (String) -> Unit,
    modifier: Modifier,
) {
    val shell = appAccent("")
    val fill = when {
        quiet || !primary -> Color.Transparent
        !action.enabled -> Surface.border
        destructive || action.destructive -> StateColor.Red.fill
        else -> shell.fill
    }
    val ink = when {
        quiet -> Surface.meta
        !primary -> Surface.ink
        !action.enabled -> Surface.meta
        else -> shell.onFill
    }
    Text(
        action.label,
        color = ink,
        fontSize = 15.sp,
        fontWeight = if (quiet) FontWeight.Medium else FontWeight.SemiBold,
        textAlign = TextAlign.Center,
        modifier = modifier
            .heightIn(min = CHAT_TARGET)
            .wrapContentHeight(Alignment.CenterVertically)
            .clip(CircleShape)
            .background(fill)
            .then(if (primary || quiet) Modifier else Modifier.border(1.dp, Surface.border, CircleShape))
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .testTag(action.selector_id)
            .padding(horizontal = if (quiet) 8.dp else 16.dp, vertical = 10.dp),
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatChangeFields(fields: List<RoomChatChangeField>, onTap: (String) -> Unit) {
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            fields.forEach { field ->
                val attention = field.missing || field.ambiguous
                val text = when {
                    field.label.isNotEmpty() && field.value_.isNotEmpty() -> "${field.label}: ${field.value_}"
                    field.label.isNotEmpty() -> field.label
                    else -> field.value_
                }
                val action = field.action
                Text(
                    text,
                    color = if (attention) StateColor.Amber.text else Surface.ink,
                    fontSize = 13.sp,
                    fontWeight = if (attention) FontWeight.SemiBold else FontWeight.Normal,
                    modifier = Modifier
                        .clip(CircleShape)
                        .background(if (attention) StateColor.Amber.tint else Surface.fill)
                        .border(1.dp, if (attention) StateColor.Amber.fill else Surface.line, CircleShape)
                        .then(
                            if (action != null) {
                                Modifier
                                    .heightIn(min = CHAT_TARGET)
                                    .wrapContentHeight(Alignment.CenterVertically)
                                    .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
                                    .testTag(action.selector_id)
                            } else {
                                Modifier
                            },
                        )
                        .padding(horizontal = 10.dp, vertical = 5.dp),
                )
            }
        }
        fields.forEach { field ->
            if (field.question.isNotEmpty() || field.choices.isNotEmpty()) {
                val attention = field.missing || field.ambiguous
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (field.question.isNotEmpty()) {
                        Text(field.question, color = if (attention) StateColor.Amber.text else Surface.meta, fontSize = 13.sp)
                    }
                    if (field.choices.isNotEmpty()) ChatChips(field.choices, onTap)
                }
            }
        }
    }
}
