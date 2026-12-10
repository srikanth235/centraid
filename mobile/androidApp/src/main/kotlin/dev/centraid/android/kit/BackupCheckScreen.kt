package dev.centraid.android.kit

import androidx.compose.ui.Alignment
import dev.centraid.android.theme.centraidDark
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import centraid.core.v1.BackupCheckAction
import centraid.core.v1.BackupCheckEvent
import centraid.core.v1.BackupCheckRow
import centraid.core.v1.BackupCheckState
import centraid.core.v1.BackupCheckTone

/**
 * CHECK MY BACKUP (#1188, B6): a page pushed from Backup's Recovery section. Every word and the
 * bar's fraction are the view's: the intro, one block per device (what was found, then how), the
 * determinate bar while a check runs, and the status line at the foot. A tap is a
 * [BackupCheckEvent]; a pop is the shell's. Same selector ids as the SwiftUI page.
 */
@Composable
public fun BackupCheckScreen(
    state: BackupCheckState,
    onEvent: (BackupCheckEvent) -> Unit,
    onBack: () -> Unit,
) {
    val shown = BackupCheckControls.shown(state)
    PushedPage(
        title = state.title,
        parentTitle = state.back_label,
        onBack = onBack,

    ) {
        LazyColumn(Modifier.padding(horizontal = KitGeometry.GUTTER)) {
            item(key = "intro") {
                Column(Modifier.padding(top = 4.dp, bottom = 14.dp)) {
                    KitText(state.intro, KitType.Row, Surface.meta, modifier = Modifier.testTag(BackupCheckControls.INTRO))
                }
            }
            if (BackupCheckControls.HEADING in shown) {
                item(key = "heading") {
                    KitText(
                        state.heading.uppercase(),
                        KitType.Meta,
                        Surface.meta,
                        modifier = Modifier.padding(bottom = 6.dp).testTag(BackupCheckControls.HEADING),
                    )
                }
            }
            if (state.rows.isNotEmpty()) {
                item(key = "rows") {
                    Column(Modifier.kitCard()) {
                        val running = BackupCheckControls.BAR in shown
                        state.rows.filter { !running || it.name.isNotEmpty() }.forEach { row ->
                            if (running) RunningRow(row) else CheckRow(row)
                        }
                        if (running) {
                            KitProgressBar(
                                fraction = state.fraction,
                                modifier = Modifier.padding(start = 14.dp, end = 14.dp, bottom = 12.dp).testTag(BackupCheckControls.BAR),
                                height = 6.dp,
                            )
                        }
                    }
                }
            }
            state.status?.sentence?.takeIf { it.isNotEmpty() }?.let { sentence ->
                item(key = "status") {
                    KitText(sentence, KitType.Meta, Surface.meta, modifier = Modifier.padding(top = 8.dp).testTag("room-status-line"))
                }
            }
            val backUpNowFirst = BackupCheckControls.BACK_UP_NOW in shown
            if (backUpNowFirst) {
                item(key = "back-up-now") {
                    TonalPill(
                        label = state.back_up_now_label,
                        tag = BackupCheckControls.BACK_UP_NOW,
                        onPress = { onEvent(BackupCheckEvent(back_up_now = BackupCheckEvent.BackUpNow())) },
                    )
                }
            }
            if (BackupCheckControls.actionTag(state) != null) {
                item(key = "action") {
                    val stop = state.action == BackupCheckAction.BACKUP_CHECK_ACTION_STOP
                    val press = {
                        onEvent(
                            if (stop) {
                                BackupCheckEvent(stop = BackupCheckEvent.Stop())
                            } else {
                                BackupCheckEvent(start = BackupCheckEvent.Start())
                            },
                        )
                    }
                    val tag = BackupCheckControls.actionTag(state) ?: BackupCheckControls.START
                    if (stop) {
                        TonalPill(label = state.action_label, tag = tag, onPress = press)
                    } else if (backUpNowFirst) {
                        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                            Text(
                                state.action_label,
                                style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                                color = Surface.ink,
                                modifier = Modifier
                                    .heightIn(min = KitGeometry.ROW_MIN)
                                    .clickable(onClick = press)
                                    .padding(vertical = 12.dp, horizontal = 12.dp)
                                    .testTag(tag)
                                    .semantics { role = Role.Button },
                            )
                        }
                    } else {
                        InkButton(
                            label = state.action_label,
                            onPress = press,
                            modifier = Modifier.padding(top = 14.dp),
                            testTag = tag,
                        )
                    }
                }
            }
        }
    }
}

/** The board's soft pill: the app's wash under its text colour (BackupCheck's Back up now, BackupCheckRunning's Stop). */
@Composable
private fun TonalPill(label: String, tag: String, onPress: () -> Unit) {
    val accent = appAccent()
    Box(
        Modifier
            .fillMaxWidth()
            .padding(top = 14.dp)
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(percent = 50))
            .background(accent.tint ?: accent.wash(centraidDark()))
            .clickable(onClick = onPress)
            .testTag(tag)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
            color = accent.text,
            modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp),
        )
    }
}

/** A RUNNING CHECK'S ONE ROW: the device left, "N of M parts" right; the bar under it is the card's. */
@Composable
private fun RunningRow(row: BackupCheckRow) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = KitGeometry.ROW_MIN)
            .padding(horizontal = 14.dp, vertical = 10.dp)
            .testTag(BackupCheckControls.rowTag(row.gateway_id))
            .semantics(mergeDescendants = true) {
                contentDescription = listOf(row.name, row.line, row.detail).filter { it.isNotEmpty() }.joinToString(". ")
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        KitText(row.name, KitType.Row, Surface.ink, modifier = Modifier.weight(1f))
        val trailing = listOf(row.line, row.detail).filter { it.isNotEmpty() }.joinToString(" ")
        if (trailing.isNotEmpty()) KitText(trailing, KitType.Meta, Surface.meta)
    }
}

@Composable
private fun CheckRow(row: BackupCheckRow) {
    val ink = when (BackupCheckControls.ink(row.tone)) {
        "bad" -> StateColor.Red.text
        "ok" -> Surface.ink
        else -> Surface.meta
    }
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
        val tone = BackupCheckControls.ink(row.tone)
        Box(
            Modifier
                .padding(start = 14.dp)
                .size(30.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(
                    when (tone) {
                        "bad" -> StateColor.Red.fill
                        "ok" -> StateColor.Green.fill
                        else -> Surface.fill
                    },
                )
                .clearAndSetSemantics { },
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(
                when (tone) {
                    "bad" -> "X"
                    "ok" -> "Check"
                    else -> "Clock"
                },
                if (tone == "bad" || tone == "ok") Color.White else Surface.meta,
                size = 16.dp,
            )
        }
        Column(
            Modifier
                .weight(1f)
                .heightIn(min = KitGeometry.ROW_MIN)
                .padding(horizontal = 14.dp, vertical = 10.dp)
                .testTag(BackupCheckControls.rowTag(row.gateway_id))
                .semantics(mergeDescendants = true) {
                    contentDescription = listOf(row.name, row.line, row.detail).filter { it.isNotEmpty() }.joinToString(". ") { it.removeSuffix(".") }
                },
        ) {
            KitText(row.name, KitType.Row, Surface.ink)
            if (row.line.isNotEmpty()) KitText(row.line, KitType.Row, ink)
            if (row.detail.isNotEmpty()) KitText(row.detail, KitType.Row, Surface.meta)
        }
        }
        Spacer(Modifier.fillMaxWidth().height(KitGeometry.HAIRLINE).background(Surface.line))
    }
}
