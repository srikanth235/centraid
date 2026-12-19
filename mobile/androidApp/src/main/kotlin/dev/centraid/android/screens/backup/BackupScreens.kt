package dev.centraid.android.screens.backup

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.runtime.CompositionLocalProvider
import dev.centraid.android.kit.KitGeometry
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import dev.centraid.android.kit.LocalChoiceStack
import dev.centraid.android.kit.SheetOutline
import dev.centraid.android.kit.SheetPrimary
import dev.centraid.android.kit.SheetRoom
import dev.centraid.android.kit.KitPillButton
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.shape.RoundedCornerShape
import centraid.core.v1.BackupCondition
import centraid.core.v1.BackupLine
import dev.centraid.android.kit.KitSwitch
import dev.centraid.android.R
import dev.centraid.android.kit.readableColumn
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.ConfirmSheet
import dev.centraid.android.kit.KitTile
import dev.centraid.android.kit.WholeTokensText
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.android.kit.unitsJoined
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.tokenSp
import dev.centraid.android.screens.words.WordsCallout
import dev.centraid.android.screens.words.WordsTonalButton
import dev.centraid.android.theme.centraidDark
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.BackupAppRow
import centraid.core.v1.BackupHomeData
import dev.centraid.android.kit.PushedPage
import centraid.core.v1.BackupDevicePage
import centraid.core.v1.BackupDestinationRow
import centraid.core.v1.BackupHomeEvent
import centraid.core.v1.BackupHomeState
import centraid.core.v1.BackupInk
import centraid.core.v1.Route
import dev.centraid.android.kit.ReadStateView
import dev.centraid.android.kit.InkButton
import dev.centraid.android.kit.KitProgressBar
import dev.centraid.android.kit.KitSpinner
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.kitTextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import dev.centraid.android.kit.OutlineButton
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType
import dev.centraid.design.CentraidGeometry

// THE BACKUP SCREEN (`backup.home`; #1080, #1135). Home's half of the backup is
// the vault lockup's status line (`VaultHeader`, R-ONBOARD-11).
//
// **THESE VIEWS DECIDE NOTHING** (R-1047-K1). Every sentence — the line and its
// detail, each reason something waits, each gateway's last word, every control's
// label, the rule's three choices and which is picked, what the last act did, why
// the phone will not wake Centraid — arrives in `BackupHomeState`, and so do the
// page's one Ink button and whether "Back up now" may be pressed. What is the
// shell's is what only a platform can do: ask for the notification grant when
// "Back up now" is tapped, say whether the system is holding Centraid back to
// save battery, and hand pairing a new gateway and the recovery key to their
// pages. The iOS twin is `mobile/iosApp/Sources/BackupViews.swift`; the two read
// the same names.

/**
 * THE BACKUP SCREEN: where the backup stands, the three controls, the gateways this
 * phone backs up to and where the recovery key is.
 *
 * The rule is written, and the pass service told, by the Backup screen in Rust
 * (`RuleChosen`); pairing and the recovery key are the routes its view carries
 * (`add_destination`, `key_show`), pushed by [onOpen].
 */
@Composable
internal fun BackupHomeScreen(
    state: BackupHomeState,
    onEvent: (BackupHomeEvent) -> Unit,
    onOpen: (Route) -> Unit,
    onBack: () -> Unit = {},
) {
    // THE READ IS THE KIT'S PAGE STATE (#1185): loading, failure with Retry, and the page under the
    // one sentence a refresh that failed leaves.
    ReadStateView(
        page = state.page!!,
        onRetry = { onEvent(BackupHomeEvent(retry = BackupHomeEvent.Retry())) },
    ) {
        val data = state.data_ ?: return@ReadStateView
        if (data.close) {
            androidx.compose.runtime.LaunchedEffect(Unit) { onBack() }
            return@ReadStateView
        }
        data.device?.let { device ->
            BackupDevicePageView(data.title, device, onEvent, onBack)
            return@ReadStateView
        }
        // BEFORE PAIRING (BackupUnpaired): one card, two steps and a footnote, and nothing else.
        if (data.unpaired != null) BackupUnpairedPage(data, onOpen) else BackupPage(data, onEvent, onOpen)
    }
}

/**
 * BEFORE PAIRING (BackupUnpaired): the card, "To pair" and its two steps, and the footnote. Every word is
 * `model.unpaired`'s; the card's button is the page's pairing route. The SwiftUI twin is `unpairedPage`.
 */
@Composable
private fun BackupUnpairedPage(model: BackupHomeData, onOpen: (Route) -> Unit) {
    val unpaired = model.unpaired ?: return
    Column(
        Modifier
            .fillMaxSize()
            .background(Surface.page)
            .verticalScroll(rememberScrollState())
            .readableColumn()
            .padding(horizontal = CentraidGeometry.PAGE_MARGIN.dp, vertical = 16.dp)
            .testTag("backup-screen"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            model.title,
            style = centraidType("title"),
            color = Surface.ink,
            modifier = Modifier.padding(horizontal = 4.dp).testTag("backup-title").semantics { heading() },
        )
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            val tint = StateColor.Amber.text
            Box(
                Modifier.size(52.dp).clip(CircleShape).background(StateColor.Amber.tint).clearAndSetSemantics { },
                contentAlignment = Alignment.Center,
            ) { CentraidIcon(iconKey = "Refresh", tint = tint, size = 24.dp) }
            Text(
                unpaired.title,
                style = centraidType("title").copy(fontSize = tokenSp(R.dimen.centraid_text_section)),
                color = Surface.ink,
                textAlign = TextAlign.Center,
                modifier = Modifier.semantics { heading() },
            )
            Sentence(unpaired.body, centred = true)
            KitPillButton(
                label = unpaired.action_label,
                testTag = "backup-add-destination",
                modifier = Modifier.padding(top = 6.dp),
                onPress = { model.add_destination?.let(onOpen) },
            )
        }
        Group(unpaired.steps_heading) {
            unpaired.steps.forEachIndexed { index, step ->
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 12.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Box(Modifier.size(24.dp).background(Surface.fill, CircleShape), contentAlignment = Alignment.Center) {
                        Text("${index + 1}", style = centraidType("annotLabel"), color = Surface.ink)
                    }
                    Text(
                        androidx.compose.ui.text.buildAnnotatedString {
                            append(step.before)
                            // A COMMAND WRAPS ONLY AT ITS SPACES (#1202): its hyphen is a non-breaking one (display only; copy keeps
                            // the ASCII), and a word is never split.
                            if (step.command.isNotEmpty()) {
                                withStyle(
                                    androidx.compose.ui.text.SpanStyle(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace),
                                ) { append(step.command.replace('-', '\u2011')) }
                            }
                            append(step.after)
                        },
                        style = kitTextStyle(KitType.Row),
                        color = Surface.ink,
                    )
                }
                if (index < unpaired.steps.size - 1) RowRule()
            }
        }
        Sentence(unpaired.foot)
    }
}

@Composable
private fun BackupPage(
    model: BackupHomeData,
    onEvent: (BackupHomeEvent) -> Unit,
    onOpen: (Route) -> Unit,
) {
    val onAddDestination = { model.add_destination?.let(onOpen); Unit }
    val onShowWords = { model.key_show?.let(onOpen); Unit }
    val context = LocalContext.current
    // Notifications are asked for once, by the sheet after pairing; backing up never raises a prompt.
    val onBackUpNow: () -> Unit = { onEvent(BackupHomeEvent(back_up_now = BackupHomeEvent.BackUpNow())) }
    val line = model.line
    // WHETHER THE SYSTEM IS HOLDING CENTRAID BACK is the platform's to say; WHEN it
    // matters (a backlog that stood a day) is the screen's.
    val batteryHeld = model.battery_sentence.isNotEmpty() && !ignoresBatteryOptimizations(context)
    Column(
        Modifier
            .fillMaxSize()
            .background(Surface.page)
            .imePadding()
            .verticalScroll(rememberScrollState())
            .readableColumn()
            .padding(horizontal = CentraidGeometry.PAGE_MARGIN.dp, vertical = 16.dp)
            .testTag("backup-screen"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            model.title,
            style = centraidType("title"),
            color = Surface.ink,
            modifier = Modifier.padding(horizontal = 4.dp).testTag("backup-title").semantics { heading() },
        )
        // THE ONE-TIME PROMPT after the first confirmed backup (#1188, NB5): dismissible, no checkbox.
        val covered = LocalUnderSheet.current
        model.key_prompt?.takeIf { !covered }?.let { prompt ->
            val answered = { onEvent(BackupHomeEvent(key_prompt_answered = BackupHomeEvent.KeyPromptAnswered())) }
            AskSheet(
                icon = "Key",
                title = prompt.title,
                body = prompt.body,
                accept = prompt.save_label,
                decline = prompt.not_now_label,
                testTag = "backup-key-prompt",
                onAccept = { answered(); prompt.save?.let(onOpen) },
                onDecline = answered,
            )
        }
        // THE ASK FOR NOTIFICATIONS after the first device is paired (#1188, NB2): the explanation first,
        // the system prompt only after "Allow notifications".
        model.notify_ask?.takeIf { !covered }?.let { ask ->
            AskSheet(
                icon = "Bell",
                title = ask.title,
                body = ask.body,
                accept = ask.allow_label,
                decline = ask.not_now_label,
                testTag = "backup-notify",
                onAccept = { onEvent(BackupHomeEvent(notify_allow = BackupHomeEvent.NotifyAllow())) },
                onDecline = { onEvent(BackupHomeEvent(notify_not_now = BackupHomeEvent.NotifyNotNow())) },
            )
        }
        // WHEN BACKUP ALERTS CANNOT ARRIVE, the phone's sentence, with Settings when Settings mends it.
        if (model.notify_off.isNotEmpty()) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Sentence(model.notify_off, "backup-notify-off")
                if (model.notify_settings_label.isNotEmpty()) {
                    Text(
                        model.notify_settings_label,
                        style = centraidType("body"),
                        color = appAccent("").text,
                        modifier = Modifier
                            .heightIn(min = CentraidGeometry.TARGET_MIN_COARSE.dp)
                            .clickable(role = Role.Button) { onEvent(BackupHomeEvent(notify_open_settings = BackupHomeEvent.NotifyOpenSettings())) }
                            .testTag("backup-notify-settings"),
                    )
                }
            }
        }
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            // WHEN ALL IS WELL the card is one compact line, the mark beside its words (BackupSettings), and at the
            // largest text the mark goes back over the words; any other state keeps the mark over centred words (BackupBehind, BackupRunning, BackupFailed).
            val compact = model.condition == BackupCondition.BACKUP_CONDITION_UP_TO_DATE && !rememberLargestText()
            val mark: @Composable () -> Unit = {
                Box(
                    Modifier.size(40.dp).clip(CircleShape).background(conditionGround(model)).clearAndSetSemantics { },
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon(iconKey = model.mark, tint = conditionTint(model), size = 20.dp)
                }
            }
            val words: @Composable (Boolean) -> Unit = { centred ->
                Column(
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                    horizontalAlignment = if (centred) Alignment.CenterHorizontally else Alignment.Start,
                ) {
                    Text(
                        line?.sentence.orEmpty(),
                        style = centraidType("title").copy(fontSize = tokenSp(R.dimen.centraid_text_section)),
                        color = Surface.ink,
                        textAlign = if (centred) TextAlign.Center else TextAlign.Start,
                    )
                    line?.detail?.takeIf(String::isNotEmpty)?.let { detail -> Sentence(detail, centred = centred) }
                    if (model.last_good.isNotEmpty()) Sentence(model.last_good, "backup-last-good", centred = centred)
                }
            }
            if (compact) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    mark()
                    Box(Modifier.weight(1f)) { words(false) }
                }
            } else {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    mark()
                    words(true)
                }
            }
            // WHY THE DEVICE IS NOT ANSWERING is an amber callout of its own, not a quiet line.
            if (model.reason.isNotEmpty()) WordsCallout(model.reason, StateColor.Amber, testTag = "backup-reason")
            val waiting = line?.waiting.orEmpty().map { it.sentence }.filter { it.isNotEmpty() }
            val besideBar = model.progress.isNotEmpty() && model.progress_known
            if (model.progress.isNotEmpty()) {
                if (model.progress_known) {
                    // THE RUN'S BAR (BackupRunning): what a gateway has acknowledged of the whole,
                    // and the bytes still to go under it.
                    Column(
                        Modifier.padding(top = 6.dp).testTag("backup-progress").semantics(mergeDescendants = true) { },
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        KitProgressBar(model.progress_fraction, height = 6.dp, fill = appAccent("").text)
                        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                            Text(
                                model.progress,
                                style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                                color = appAccent("").text,
                            )
                            waiting.forEach { Text(it, style = kitTextStyle(KitType.Meta), color = Surface.meta) }
                        }
                    }
                } else {
                    Row(
                        Modifier.testTag("backup-progress").semantics(mergeDescendants = true) { },
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) { KitSpinner(model.progress) }
                }
            }
            if (!besideBar) waiting.forEach { Sentence(it) }
            if (model.background_notice.isNotEmpty()) Sentence(model.background_notice, "backup-background-notice")
            if (batteryHeld) {
                Sentence(model.battery_sentence)
                if (model.battery_label.isNotEmpty()) {
                    OutlineButton(label = model.battery_label, testTag = "backup-battery") { openBatterySettings(context) }
                }
            }
            if (model.notice.isNotEmpty()) Sentence(model.notice, "backup-notice")
            if (model.card_back_up_now) {
                CardPill(label = model.back_up_now_label, testTag = "backup-card-now", onPress = onBackUpNow)
            } else if (model.back_up_now_label.isEmpty() && model.destinations.isEmpty() && model.add_destination_label.isNotEmpty()) {
                CardPill(label = model.add_destination_label, testTag = "backup-add-destination", onPress = onAddDestination)
            }
            // A DEVICE THAT NO LONGER KNOWS THIS PHONE (ruling 28): the card that says "Pair it again" carries
            // the way back, the same pairing page as the row below.
            if (model.pair_again_label.isNotEmpty()) {
                CardPill(label = model.pair_again_label, testTag = "backup-card-pair-again", onPress = { model.pair_again?.let(onOpen) })
            }
            // THE WAY BACK ON A VAULT ANOTHER PHONE TOOK (BackupMovedOn, #1301): an outlined verb that
            // asks first. Cancel, a swipe away and Back are one answer.
            if (model.use_phone_label.isNotEmpty()) {
                CompositionLocalProvider(LocalChoiceStack provides true) {
                    OutlineButton(
                        label = model.use_phone_label,
                        testTag = "backup-use-phone",
                        onPress = { onEvent(UsePhone.pressed) },
                    )
                }
            }
            model.use_phone?.let { asked ->
                ConfirmSheet(
                    confirm = asked,
                    onConfirm = { onEvent(UsePhone.confirmed) },
                    onDismiss = { onEvent(UsePhone.declined) },
                )
            }
        }
        if (model.apps.isNotEmpty()) Group(model.apps_heading) { Apps(model.apps) }
        if (model.destinations.isNotEmpty()) {
            Group(model.devices_heading) { Destinations(model, onEvent, onOpen, onAddDestination) }
        } else if (model.add_destination_label.isNotEmpty()) {
            Group("") { AddDevice(model.add_destination_label, onAddDestination) }
        }
        if (model.rule_choices.isNotEmpty()) {
            Group(model.travel_heading) {
                // THE THREE RULES, INLINE (BackupSettingsEnd): each its sentence beside its mark.
                run {
                    model.rule_choices.forEachIndexed { index, choice ->
                        if (index > 0) RowRule()
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = 44.dp)
                                .clickable {
                                    onEvent(BackupHomeEvent(rule_chosen = BackupHomeEvent.RuleChosen(stored = choice.stored)))
                                }
                                .padding(horizontal = 16.dp, vertical = 8.dp)
                                .testTag("backup-rule-" + choice.stored)
                                .semantics(mergeDescendants = true) {
                                    contentDescription = choice.sentence
                                    if (choice.picked) this.selected = true
                                },
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            RuleMark(choice.picked)
                            Text(choice.sentence, style = centraidType("body"), color = Surface.ink)
                        }
                    }
                }
            }
            if (model.posture.isNotEmpty()) {
                Box(Modifier.padding(horizontal = 4.dp)) { Sentence(model.posture, "backup-posture") }
            }
            if (model.include_videos_label.isNotEmpty()) {
                Group("") {
                    Row(
                        // THE WHOLE ROW IS THE SWITCH: a label beside a switch is a word nobody can press, and a screen
                        // reader gets one control named by the row. Same size as before.
                        Modifier.fillMaxWidth().heightIn(min = 52.dp)
                            .toggleable(
                                value = model.include_videos,
                                role = Role.Switch,
                                onValueChange = { onEvent(BackupHomeEvent(set_include_videos = BackupHomeEvent.SetIncludeVideos(include = it))) },
                            )
                            .padding(horizontal = 16.dp).testTag("backup-include-videos"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text(model.include_videos_label, style = centraidType("body"), color = Surface.ink, modifier = Modifier.weight(1f))
                        KitSwitch(checked = model.include_videos, onCheckedChange = null)
                    }
                }
            }
        }
        // THE PAGE'S FULL-WIDTH "Back up now" (BackupSettingsEnd): the one ink key when Rust names it the
        // page's act, tonal beside another (a key warning's "Show recovery key").
        if (model.back_up_now_label.isNotEmpty() && model.back_up_now_enabled) {
            if (model.ink == BackupInk.BACKUP_INK_BACK_UP_NOW) {
                InkButton(label = model.back_up_now_label, testTag = "backup-now", onPress = onBackUpNow)
            } else {
                WordsTonalButton(label = model.back_up_now_label, testTag = "backup-now", onPress = onBackUpNow)
            }
        }
        if (model.key_heading.isNotEmpty() || model.restore_label.isNotEmpty() || model.check_label.isNotEmpty()) {
            Group(model.recovery_heading.ifEmpty { model.key_heading }) {
                if (model.key_heading.isNotEmpty()) {
                    val open = model.key_show_label.isNotEmpty()
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .clickable(enabled = open, onClick = onShowWords)
                            .padding(horizontal = 12.dp)
                            .testTag("backup-show-key")
                            .semantics(mergeDescendants = true) { contentDescription = model.key_show_label + ". " + model.key_summary },
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        KitTile(iconKey = "Key", size = 32.dp)
                        Column(Modifier.weight(1f)) {
                            Text(model.key_heading, style = centraidType("body"), color = Surface.ink)
                            Text(
                                model.key_summary,
                                style = centraidType("annotLabel"),
                                color = if (model.key_warning) StateColor.Amber.text else Surface.meta,
                            )
                        }
                        if (open) CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
                    }
                    Box(Modifier.padding(horizontal = 16.dp, vertical = 10.dp).testTag("backup-key-line")) {
                        Text(model.key_line, style = centraidType("annotLabel"), color = Surface.meta)
                    }
                    if (model.key_sync_label.isNotEmpty()) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = CentraidGeometry.TARGET_MIN_COARSE.dp)
                                .clickable(role = Role.Button) {
                                    onEvent(BackupHomeEvent(set_key_sync = BackupHomeEvent.SetKeySync(on = !model.key_synced)))
                                }
                                .padding(horizontal = 16.dp)
                                .testTag("backup-key-sync"),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            Text(model.key_sync_label, style = centraidType("body"), color = appAccent("").text)
                        }
                    }
                    // MOVING THE RECOVERY KEY ASKS FIRST (BackupKeyMove): Rust holds the ask.
                    model.key_move?.let { asked ->
                        ConfirmSheet(
                            confirm = asked,
                            onConfirm = { onEvent(BackupHomeEvent(key_move_confirmed = BackupHomeEvent.KeyMoveConfirmed())) },
                            onDismiss = { onEvent(BackupHomeEvent(key_move_cancelled = BackupHomeEvent.KeyMoveCancelled())) },
                        )
                    }
                }
                if (model.check_label.isNotEmpty()) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .clickable { model.check?.let(onOpen) }
                            .padding(horizontal = 12.dp)
                            .testTag("backup-check"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        KitTile(iconKey = "Check", size = 32.dp)
                        Column(Modifier.weight(1f)) {
                            Text(model.check_label, style = centraidType("body"), color = Surface.ink)
                            if (model.check_status.isNotEmpty()) {
                                Text(
                                    model.check_status,
                                    style = centraidType("annotLabel"),
                                    color = if (model.check_warning) StateColor.Amber.text else Surface.meta,
                                    modifier = Modifier.testTag("backup-check-status"),
                                )
                            }
                            if (model.check_rate.isNotEmpty()) {
                                Text(
                                    model.check_rate,
                                    style = centraidType("annotLabel"),
                                    color = Surface.meta,
                                    modifier = Modifier.testTag("backup-check-rate"),
                                )
                            }
                        }
                        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
                    }
                }
                if (model.restore_label.isNotEmpty()) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .clickable { onEvent(BackupHomeEvent(restore_pressed = BackupHomeEvent.RestorePressed())) }
                            .padding(horizontal = 12.dp)
                            .testTag("backup-restore"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        KitTile(iconKey = "History", size = 32.dp)
                        Text(model.restore_label, style = centraidType("body"), color = Surface.ink, modifier = Modifier.weight(1f))
                        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
                    }
                }
            }
        }
    }
}

private val CardRadius = 16.dp

internal val LocalUnderSheet = androidx.compose.runtime.compositionLocalOf { false }

@Composable
private fun conditionGround(model: BackupHomeData) = when (model.condition) {
    BackupCondition.BACKUP_CONDITION_UP_TO_DATE -> StateColor.Green.tint
    BackupCondition.BACKUP_CONDITION_RUNNING, BackupCondition.BACKUP_CONDITION_CATCHING_UP -> Surface.fill
    BackupCondition.BACKUP_CONDITION_NOT_REACHED, BackupCondition.BACKUP_CONDITION_ATTENTION -> StateColor.Amber.tint
    else -> if (model.line?.tone == BackupLine.Tone.TONE_URGENT) StateColor.Red.tint else StateColor.Amber.tint
}

@Composable
private fun conditionTint(model: BackupHomeData) = when (model.condition) {
    BackupCondition.BACKUP_CONDITION_UP_TO_DATE -> StateColor.Green.text
    BackupCondition.BACKUP_CONDITION_RUNNING, BackupCondition.BACKUP_CONDITION_CATCHING_UP -> Surface.meta
    BackupCondition.BACKUP_CONDITION_NOT_REACHED, BackupCondition.BACKUP_CONDITION_ATTENTION -> StateColor.Amber.text
    else -> if (model.line?.tone == BackupLine.Tone.TONE_URGENT) StateColor.Red.text else StateColor.Amber.text
}

/**
 * WHETHER THE SYSTEM IS HOLDING CENTRAID BACK TO SAVE BATTERY. A platform fact only
 * the shell can read; the screen says WHEN it matters (a backlog that has stood for a
 * day), this says WHETHER it applies.
 */
private fun ignoresBatteryOptimizations(context: Context): Boolean =
    context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName) ?: true

/**
 * The system's own list, where the member chooses. Not the direct per-app request:
 * that needs a permission the store polices, and the choice is the member's to make
 * on the system's page.
 */
private fun openBatterySettings(context: Context) {
    runCatching {
        context.startActivity(
            Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }
}

/** ONE GROUP: its name in the small caps rung over one card of rows. */
@Composable
private fun Group(heading: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (heading.isNotEmpty()) {
            Text(
                heading.uppercase(),
                style = kitTextStyle(KitType.Group),
                color = Surface.meta,
                modifier = Modifier.padding(start = 4.dp, top = 12.dp).semantics { heading() },
            )
        }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card)) { content() }
    }
}

@Composable
private fun RowRule() {
    Box(Modifier.fillMaxWidth().padding(start = 56.dp).height(CentraidGeometry.HAIRLINE.dp).background(Surface.line))
}

/** THE RULE'S CHOICE MARK: a ring, filled with a check when picked. */
@Composable
private fun RuleMark(picked: Boolean) {
    Box(
        Modifier.size(22.dp)
            .background(if (picked) Surface.ink else Color.Transparent, CircleShape)
            .border(1.5.dp, if (picked) Surface.ink else Surface.border, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        if (picked) CentraidIcon(iconKey = "Check", tint = Surface.page, size = 14.dp)
    }
}

@Composable
private fun AskSheet(
    icon: String,
    title: String,
    body: String,
    accept: String,
    decline: String,
    testTag: String,
    onAccept: () -> Unit,
    onDecline: () -> Unit,
) {
    SheetRoom(
        title = "",
        onDismiss = onDecline,
        primary = SheetPrimary(
            label = accept,
            testTag = if (testTag == "backup-notify") "backup-notify-allow" else "$testTag-save",
            onPress = onAccept,
        ),
        outlines = listOf(SheetOutline(label = decline, testTag = "$testTag-not-now", link = true, onPress = onDecline)),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER).testTag("$testTag-ask"),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                Modifier.size(52.dp).clip(CircleShape).background(StateColor.Amber.tint).clearAndSetSemantics { },
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(iconKey = icon, tint = StateColor.Amber.text, size = 26.dp)
            }
            Text(
                title,
                style = centraidType("title").copy(fontSize = tokenSp(R.dimen.centraid_text_section)),
                color = Surface.ink,
                textAlign = TextAlign.Center,
                modifier = Modifier.semantics { heading() },
            )
            Text(
                body,
                style = kitTextStyle(KitType.Row),
                color = Surface.body,
                textAlign = TextAlign.Center,
            )
        }
    }
}

/** One of the screen's sentences, drawn quietly. */
@Composable
private fun Sentence(text: String, testTag: String? = null, centred: Boolean = false, amber: Boolean = false) {
    val ink = if (amber) StateColor.Amber.text else Surface.meta
    val mod = if (testTag == null) Modifier else Modifier.testTag(testTag)
    // A device's address stays whole and a number keeps its unit at the largest text (#1202).
    if (rememberLargestText()) {
        WholeTokensText(text, centraidType("annotLabel"), ink, mod, centred)
    } else {
        Text(
            unitsJoined(text),
            style = centraidType("annotLabel"),
            color = ink,
            textAlign = if (centred) TextAlign.Center else TextAlign.Start,
            modifier = mod,
        )
    }
}

/** THE CARD'S ONE ACT: a compact pill in the shell's wash (BackupBehind, BackupPairAgain). */
@Composable
private fun CardPill(label: String, testTag: String, onPress: () -> Unit) {
    val accent = appAccent("")
    Box(
        Modifier
            .heightIn(min = CentraidGeometry.TARGET_MIN_COARSE.dp)
            .clip(CircleShape)
            .background(accent.wash(centraidDark()))
            .clickable(onClick = onPress)
            .padding(horizontal = 18.dp)
            .testTag(testTag)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Text(label, style = kitTextStyle(KitType.Action), color = accent.text)
    }
}

@Composable
private fun AddDevice(label: String, onAddDestination: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .clickable(onClick = onAddDestination)
            .padding(horizontal = 12.dp)
            .testTag("backup-add-destination"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(32.dp), contentAlignment = Alignment.Center) {
            CentraidIcon(iconKey = "Plus", tint = appAccent("").text, size = 18.dp)
        }
        Text(label, style = centraidType("body"), color = appAccent("").text)
    }
}

/** A DEVICE'S OWN PAGE: its row, then the one destructive action behind a confirm (BackupDevice). The SwiftUI twin is `devicePage`. */
@Composable
private fun BackupDevicePageView(parentTitle: String, device: BackupDevicePage, onEvent: (BackupHomeEvent) -> Unit, onBack: () -> Unit) {
    val row = device.row ?: return
    val confirming = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
    PushedPage(title = row.label, parentTitle = parentTitle, onBack = onBack) {
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = CentraidGeometry.PAGE_MARGIN.dp)
                .padding(bottom = 24.dp)
                .testTag("backup-device-page"),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (row.held.isNotEmpty() || row.standing.isNotEmpty()) HeldLine(row, centraidType("body"), Surface.ink)
                if (row.backed_up.isNotEmpty()) Sentence(row.backed_up, amber = row.attention)
                if (row.detail.isNotEmpty()) Sentence(row.detail, amber = row.attention)
                row.notes.forEach { note -> Sentence(note, amber = true) }
                if (row.undo_label.isNotEmpty()) {
                    WordsTonalButton(label = row.undo_label, testTag = "backup-undo-" + row.gateway_id) {
                        onEvent(BackupHomeEvent(undo_held = BackupHomeEvent.UndoHeld(gateway_id = row.gateway_id)))
                    }
                }
            }
            if (device.forget_label.isNotEmpty()) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp)
                        .clip(RoundedCornerShape(CardRadius))
                        .background(Surface.card)
                        .clickable { confirming.value = true }
                        .testTag("backup-forget-" + row.gateway_id),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(device.forget_label, style = centraidType("body"), color = StateColor.Red.text)
                }
            }
        }
    }
    val confirm = device.forget_confirm
    if (confirming.value && confirm != null) {
        dev.centraid.android.kit.ConfirmSheet(
            confirm = confirm,
            onConfirm = {
                confirming.value = false
                onEvent(BackupHomeEvent(forget_destination = BackupHomeEvent.ForgetDestination(gateway_id = row.gateway_id)))
            },
            onDismiss = { confirming.value = false },
        )
    }
}

/** WHAT A DEVICE HOLDS, THEN HOW IT STANDS, one line that wraps as one; the standing is amber when someone has to act on it (BackupMovedOn, BackupBehindFull). */
@Composable
private fun HeldLine(row: BackupDestinationRow, style: androidx.compose.ui.text.TextStyle, ink: Color) {
    val separator = if (row.held.isEmpty() || row.standing.isEmpty()) "" else " \u00B7 "
    Text(
        androidx.compose.ui.text.buildAnnotatedString {
            append(unitsJoined(row.held) + separator)
            withStyle(androidx.compose.ui.text.SpanStyle(color = if (row.standing_warns) StateColor.Amber.text else ink)) {
                append(row.standing)
            }
        },
        style = style,
        color = ink,
    )
}

/** A DEVICE ON THE LIST IS A KEY WITH A CHEVRON (BackupDevice): its name, what it holds and how it stands, its notes in amber (BackupDeviceNotes, BackupHeld); its own page carries Undo and Forget. */
@Composable
private fun DeviceKey(row: BackupDestinationRow, last: Boolean, onOpen: (Route) -> Unit) {
    val stacked = rememberLargestText()
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .clickable { row.open_?.let(onOpen) }
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .semantics { contentDescription = row.accessibility_label.ifEmpty { row.label } }
            .testTag("backup-device-" + row.gateway_id),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        KitTile(iconKey = "Monitor", size = 32.dp)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            if (stacked) WholeTokensText(row.label, centraidType("body"), Surface.ink) else Text(row.label, style = centraidType("body"), color = Surface.ink)
            if (row.held.isNotEmpty() || row.standing.isNotEmpty()) HeldLine(row, centraidType("annotLabel"), Surface.meta)
            if (row.backed_up.isNotEmpty()) Sentence(row.backed_up, amber = row.attention)
            if (row.detail.isNotEmpty()) Sentence(row.detail, amber = row.attention)
            row.notes.forEach { note -> Sentence(note, amber = true) }
        }
        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
    }
    if (!last) RowRule()
}

@Composable
private fun Destinations(model: BackupHomeData, onEvent: (BackupHomeEvent) -> Unit, onOpen: (Route) -> Unit, onAddDestination: () -> Unit) {
    val addRow = model.add_destination_label.isNotEmpty() && model.add_destination_label != model.pair_again_label
    model.destinations.forEachIndexed { index, row ->
        val last = index == model.destinations.lastIndex && !addRow
        if (row.open_ != null) {
            DeviceKey(row, last, onOpen)
            return@forEachIndexed
        }
        // THE ADDRESS WHOLE, AND ITS KEYS UNDER IT at the largest text (#1202): beside Forget the words
        // were left a sliver and "192.168.1.5" split mid-number.
        val stacked = rememberLargestText()
        val keys: @Composable () -> Unit = {
            // UNDO, only while this phone has deletes held there (#1191).
            if (row.undo_label.isNotEmpty()) {
                OutlineButton(
                    label = row.undo_label,
                    testTag = "backup-undo-" + row.gateway_id,
                    modifier = Modifier.semantics { contentDescription = row.undo_label + " " + row.label },
                ) {
                    onEvent(BackupHomeEvent(undo_held = BackupHomeEvent.UndoHeld(gateway_id = row.gateway_id)))
                }
            }
            // FORGET IS PLAIN AND VISIBLE, and needs no confirmation: it forgets this phone's pairing and
            // nothing the backup device holds, and pairing again undoes it.
            if (model.forget_label.isNotEmpty()) {
                OutlineButton(
                    label = model.forget_label,
                    testTag = "backup-forget-" + row.gateway_id,
                    modifier = Modifier.semantics { contentDescription = model.forget_label + " " + row.label },
                ) {
                    onEvent(BackupHomeEvent(forget_destination = BackupHomeEvent.ForgetDestination(gateway_id = row.gateway_id)))
                }
            }
        }
        val text: @Composable (Modifier) -> Unit = { mod ->
            Column(
                mod.clearAndSetSemantics { contentDescription = row.accessibility_label.ifEmpty { row.label } },
                verticalArrangement = Arrangement.spacedBy(1.dp),
            ) {
                if (stacked) {
                    WholeTokensText(row.label, centraidType("body"), Surface.ink)
                } else {
                    Text(row.label, style = centraidType("body"), color = Surface.ink)
                }
                if (row.held.isNotEmpty() || row.standing.isNotEmpty()) HeldLine(row, centraidType("annotLabel"), Surface.meta)
                if (row.backed_up.isNotEmpty()) Sentence(row.backed_up, amber = row.attention)
                if (row.detail.isNotEmpty()) Sentence(row.detail, amber = row.attention)
                row.notes.forEach { note -> Sentence(note, amber = true) }
            }
        }
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = if (stacked) Alignment.Top else Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            KitTile(iconKey = "Monitor", size = 32.dp)
            if (stacked) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    text(Modifier.fillMaxWidth())
                    keys()
                }
            } else {
                text(Modifier.weight(1f))
                keys()
            }
        }
        if (!last) RowRule()
    }
    if (addRow) {
        AddDevice(model.add_destination_label, onAddDestination)
    }
}

/** "IN THIS BACKUP": one row per class (records, photo previews, photos and files): its mark, what it holds, what waits, whether it is backed up. */
@Composable
private fun Apps(rows: List<BackupAppRow>) {
    val stacked = rememberLargestText()
    rows.forEachIndexed { index, row ->
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 56.dp)
                .padding(horizontal = 12.dp, vertical = 8.dp)
                .testTag("backup-class-" + row.app_id)
                .clearAndSetSemantics { contentDescription = row.accessibility_label.ifEmpty { row.name } },
            verticalAlignment = if (stacked) Alignment.Top else Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            // ONE ROW PER CLASS (#1209): its own mark, not an app's.
            KitTile(iconKey = row.icon_key, size = 32.dp)
            // THE STATUS UNDER THE NAME at the largest text (#1202): beside it "Photos" broke as "Phot / os".
            val status: @Composable () -> Unit = {
                if (row.status.isNotEmpty()) {
                    Text(
                        unitsJoined(row.status),
                        style = centraidType("annotLabel"),
                        color = if (row.waiting) StateColor.Amber.text else Surface.meta,
                    )
                }
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(row.name, style = centraidType("body"), color = Surface.ink)
                if (row.detail.isNotEmpty()) Sentence(row.detail)
                if (row.note.isNotEmpty()) Sentence(row.note)
                if (stacked) status()
            }
            if (!stacked) status()
        }
        if (index < rows.size - 1) RowRule()
    }
}

/** What "Use this phone instead" sends (#1301): only Continue confirms; Cancel, a swipe away and Back decline. */
internal object UsePhone {
    val pressed: BackupHomeEvent get() = BackupHomeEvent(use_phone_pressed = BackupHomeEvent.UsePhonePressed())
    val confirmed: BackupHomeEvent get() = BackupHomeEvent(use_phone_confirmed = BackupHomeEvent.UsePhoneConfirmed())
    val declined: BackupHomeEvent get() = BackupHomeEvent(use_phone_cancelled = BackupHomeEvent.UsePhoneCancelled())
}
