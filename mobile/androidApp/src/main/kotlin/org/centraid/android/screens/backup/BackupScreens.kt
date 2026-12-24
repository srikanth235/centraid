package org.centraid.android.screens.backup

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.runtime.CompositionLocalProvider
import org.centraid.android.kit.KitGeometry
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import org.centraid.android.kit.LocalChoiceStack
import org.centraid.android.kit.SheetOutline
import org.centraid.android.kit.SheetPrimary
import org.centraid.android.kit.SheetRoom
import org.centraid.android.kit.KitPillButton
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
import centraid.core.v1.BackupCard
import centraid.core.v1.BackupCardAction
import centraid.core.v1.BackupMarkTone
import org.centraid.android.kit.KitSwitch
import org.centraid.android.R
import org.centraid.android.kit.readableColumn
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.ConfirmSheet
import org.centraid.android.kit.KitTile
import org.centraid.android.kit.WholeTokensText
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.unitsJoined
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.StatusLine
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.tokenSp
import org.centraid.android.screens.words.WordsCallout
import org.centraid.android.kit.KitTonalButton
import org.centraid.android.theme.centraidDark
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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.BackupAppRow
import centraid.core.v1.BackupHomeData
import org.centraid.android.kit.PushedPage
import centraid.core.v1.BackupDevicePage
import centraid.core.v1.BackupDestinationRow
import centraid.core.v1.BackupHomeEvent
import centraid.core.v1.BackupHomeState
import centraid.core.v1.Route
import org.centraid.android.kit.ReadStateView
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitProgressBar
import org.centraid.android.kit.KitSpinner
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.kitTextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import org.centraid.android.kit.OutlineButton
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidType
import org.centraid.design.CentraidGeometry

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
            BackupDevicePageView(data, device, onEvent, onBack)
            return@ReadStateView
        }
        if (data.back_label.isEmpty()) {
            // THE BACKUP PLACE stands on the band: no way back, and its message over the foot.
            Box(Modifier.fillMaxSize()) {
                BackupPage(data, onEvent, onOpen)
                StatusLine(data.status, Modifier.align(Alignment.BottomCenter))
            }
        } else {
            PushedPage(
                title = data.title,
                parentTitle = data.back_label,
                onBack = onBack,
                titleTag = "backup-title",
                statusLine = { StatusLine(data.status) },
            ) { BackupPage(data, onEvent, onOpen) }
        }
    }
}

@Composable
private fun BackupPage(
    model: BackupHomeData,
    onEvent: (BackupHomeEvent) -> Unit,
    onOpen: (Route) -> Unit,
) {
    val onShowWords = { model.key_show?.let(onOpen); Unit }
    val context = LocalContext.current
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
            .padding(horizontal = KitGeometry.GUTTER)
            .padding(top = if (model.back_label.isEmpty()) 0.dp else 16.dp, bottom = 16.dp)
            .testTag("backup-screen"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (model.back_label.isEmpty()) {
            Box(Modifier.heightIn(min = KitGeometry.HEADER_ROW_MIN), contentAlignment = Alignment.CenterStart) {
                KitText(model.title, KitType.AppTitle, Surface.ink, Modifier.testTag("backup-title").semantics { heading() })
            }
        }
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
        if (!model.options_page) {
            model.card?.let { card -> StatusCard(card, model, onEvent, onOpen) }
        }
        model.use_phone?.let { asked ->
            ConfirmSheet(
                confirm = asked,
                onConfirm = { onEvent(UsePhone.confirmed) },
                onDismiss = { onEvent(UsePhone.declined) },
            )
        }
        // MOVING THE RECOVERY KEY ASKS FIRST (BackupKeyMove): Rust holds the ask.
        model.key_move?.let { asked ->
            ConfirmSheet(
                confirm = asked,
                onConfirm = { onEvent(BackupHomeEvent(key_move_confirmed = BackupHomeEvent.KeyMoveConfirmed())) },
                onDismiss = { onEvent(BackupHomeEvent(key_move_cancelled = BackupHomeEvent.KeyMoveCancelled())) },
            )
        }
        if (model.options_page) {
            OptionsPage(model, batteryHeld, onEvent)
            return@Column
        }
        // WHEN BACKUP ALERTS CANNOT ARRIVE, the phone's sentence in the attention tone under the card,
        // with Settings when Settings mends it (BackupNotifyOff).
        if (model.notify_off.isNotEmpty()) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(horizontal = TextEdge, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Sentence(model.notify_off, "backup-notify-off", amber = true)
                if (model.notify_settings_label.isNotEmpty()) {
                    OutlineButton(
                        label = model.notify_settings_label,
                        testTag = "backup-notify-settings",
                        onPress = { onEvent(BackupHomeEvent(notify_open_settings = BackupHomeEvent.NotifyOpenSettings())) },
                    )
                }
            }
        }
        model.setup?.let { setup ->
            Group("") { LinkRow("Monitor", setup.title, setup.detail, "backup-setup") { setup.open_?.let(onOpen) } }
        }
        if (model.apps.isNotEmpty()) Group(model.apps_heading) { Apps(model.apps) }
        if (model.destinations.isNotEmpty()) {
            Group(model.devices_heading) { Destinations(model, onEvent, onOpen) }
        }
        if (model.key_heading.isNotEmpty() || model.restore_label.isNotEmpty() || model.check_label.isNotEmpty()) {
            Group(model.recovery_heading) {
                if (model.key_heading.isNotEmpty()) {
                    val open = model.key_show_label.isNotEmpty()
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .clickable(enabled = open, onClick = onShowWords)
                            .padding(horizontal = 12.dp, vertical = 8.dp)
                            .testTag("backup-show-key")
                            .semantics(mergeDescendants = true) { contentDescription = model.key_show_label + ". " + model.key_summary },
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(TileGap),
                    ) {
                        KitTile(iconKey = "Key", size = 32.dp, fill = StateColor.Amber.fill)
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
                }
                if (model.check_label.isNotEmpty()) {
                    if (model.key_heading.isNotEmpty()) RowRule()
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .clickable { model.check?.let(onOpen) }
                            .padding(horizontal = 12.dp, vertical = 8.dp)
                            .testTag("backup-check"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(TileGap),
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
                        }
                        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
                    }
                }
                if (model.restore_label.isNotEmpty()) {
                    if (model.key_heading.isNotEmpty() || model.check_label.isNotEmpty()) RowRule()
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 56.dp)
                            .clickable { onEvent(BackupHomeEvent(restore_pressed = BackupHomeEvent.RestorePressed())) }
                            .padding(horizontal = 12.dp, vertical = 8.dp)
                            .testTag("backup-restore"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(TileGap),
                    ) {
                        KitTile(iconKey = "History", size = 32.dp)
                        Text(model.restore_label, style = centraidType("body"), color = Surface.ink, modifier = Modifier.weight(1f))
                        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
                    }
                }
            }
        }
        model.options?.let { route ->
            Group("") { LinkRow("Settings", model.options_label, model.options_detail, "backup-options") { onOpen(route) } }
        }
    }
}

internal val CardRadius = 16.dp

/** Where words start in a Backup card: at [TextEdge], or [TileEdge] in a card whose rows lead with a tile. */
private val TextEdge = KitGeometry.CARD_INSET
private val TileGap = 18.dp
private val TileEdge = 12.dp + 32.dp + TileGap

internal val LocalUnderSheet = androidx.compose.runtime.compositionLocalOf { false }

/** WHERE THE BACKUP STANDS: a mark, a title, one sentence, the run's bar and at most one button. */
@Composable
private fun StatusCard(card: BackupCard, model: BackupHomeData, onEvent: (BackupHomeEvent) -> Unit, onOpen: (Route) -> Unit) {
    val act: (() -> Unit)? = when (card.action) {
        BackupCardAction.BACKUP_CARD_ACTION_BACK_UP_NOW -> {
            { onEvent(BackupHomeEvent(back_up_now = BackupHomeEvent.BackUpNow())) }
        }
        BackupCardAction.BACKUP_CARD_ACTION_PAIR, BackupCardAction.BACKUP_CARD_ACTION_PAIR_AGAIN -> {
            { model.add_destination?.let(onOpen); Unit }
        }
        BackupCardAction.BACKUP_CARD_ACTION_USE_PHONE -> {
            { onEvent(UsePhone.pressed) }
        }
        else -> null
    }
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(
                Modifier.size(40.dp).clip(CircleShape).background(markGround(card.tone)).clearAndSetSemantics { },
                contentAlignment = Alignment.Center,
            ) { CentraidIcon(iconKey = card.mark, tint = markInk(card.tone), size = 20.dp) }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    card.title,
                    style = centraidType("title").copy(fontSize = tokenSp(R.dimen.centraid_text_sheetTitle)),
                    color = Surface.ink,
                    modifier = Modifier.semantics { heading() },
                )
                Sentence(card.sentence, "backup-card-sentence")
                if (card.note.isNotEmpty()) Sentence(card.note, "backup-card-note")
            }
        }
        if (card.running) {
            if (card.progress_known) {
                Box(Modifier.testTag("backup-progress")) { KitProgressBar(card.title, card.progress_fraction, height = 6.dp, fill = Surface.ink) }
            } else {
                KitSpinner("")
            }
        }
        if (act != null) {
            InkButton(label = card.action_label, testTag = "backup-card-action", onPress = act)
        }
    }
}

/** A row that opens a page: a tile, a name, a second line and a chevron. */
@Composable
private fun LinkRow(icon: String, title: String, detail: String, testTag: String, onPress: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(onClick = onPress).padding(horizontal = 12.dp, vertical = 8.dp).testTag(testTag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(TileGap),
    ) {
        KitTile(iconKey = icon, size = 32.dp)
        Column(Modifier.weight(1f)) {
            Text(title, style = centraidType("body"), color = Surface.ink)
            Text(detail, style = centraidType("annotLabel"), color = Surface.meta)
        }
        CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
    }
}

/** BACKUP OPTIONS: the network rule, videos, how backup runs on this phone and where the key is kept. */
@Composable
private fun OptionsPage(model: BackupHomeData, batteryHeld: Boolean, onEvent: (BackupHomeEvent) -> Unit) {
    val context = LocalContext.current
    if (model.rule_choices.isNotEmpty()) {
        Group(model.travel_heading) {
            model.rule_choices.forEachIndexed { index, choice ->
                if (index > 0) RowRule(TextEdge)
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 44.dp)
                        .clickable { onEvent(BackupHomeEvent(rule_chosen = BackupHomeEvent.RuleChosen(stored = choice.stored))) }
                        .padding(horizontal = TextEdge, vertical = 8.dp)
                        .testTag("backup-rule-" + choice.stored)
                        .semantics(mergeDescendants = true) { if (choice.picked) this.selected = true },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(choice.label, style = centraidType("body"), color = Surface.ink)
                        Sentence(choice.sentence)
                    }
                    RuleMark(choice.picked)
                }
            }
        }
        Box(Modifier.padding(horizontal = TextEdge)) { Sentence(model.rules_footnote) }
    }
    if (model.include_videos_label.isNotEmpty()) {
        Group("") {
            Row(
                // THE WHOLE ROW IS THE SWITCH: one control named by the row.
                Modifier.fillMaxWidth().heightIn(min = 52.dp)
                    .toggleable(
                        value = model.include_videos,
                        role = Role.Switch,
                        onValueChange = { onEvent(BackupHomeEvent(set_include_videos = BackupHomeEvent.SetIncludeVideos(include = it))) },
                    )
                    .padding(horizontal = TextEdge).testTag("backup-include-videos"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(Modifier.weight(1f)) {
                    Text(model.include_videos_label, style = centraidType("body"), color = Surface.ink)
                    if (model.include_videos_detail.isNotEmpty()) Sentence(model.include_videos_detail)
                }
                KitSwitch(checked = model.include_videos, onCheckedChange = null)
            }
        }
    }
    if (model.posture.isNotEmpty()) Box(Modifier.padding(horizontal = TextEdge)) { Sentence(model.posture, "backup-posture") }
    if (model.background_notice.isNotEmpty()) {
        Box(Modifier.padding(horizontal = TextEdge)) { Sentence(model.background_notice, "backup-background-notice") }
    }
    if (batteryHeld) {
        Box(Modifier.padding(horizontal = TextEdge)) { Sentence(model.battery_sentence) }
        if (model.battery_label.isNotEmpty()) {
            OutlineButton(label = model.battery_label, testTag = "backup-battery") { openBatterySettings(context) }
        }
    }
    if (model.key_line.isNotEmpty()) {
        Group(model.storage_heading) {
            Box(Modifier.padding(horizontal = TextEdge, vertical = 12.dp).testTag("backup-key-line")) { Sentence(model.key_line) }
            if (model.key_sync_label.isNotEmpty()) {
                RowRule(TextEdge)
                Box(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = CentraidGeometry.TARGET_MIN_COARSE.dp)
                        .clickable(role = Role.Button) {
                            onEvent(BackupHomeEvent(set_key_sync = BackupHomeEvent.SetKeySync(on = !model.key_synced)))
                        }
                        .padding(horizontal = TextEdge)
                        .testTag("backup-key-sync"),
                    contentAlignment = Alignment.CenterStart,
                ) { Text(model.key_sync_label, style = centraidType("body"), color = appAccent("").text) }
            }
        }
    }
}

@Composable
private fun markGround(tone: BackupMarkTone) = when (tone) {
    BackupMarkTone.BACKUP_MARK_TONE_GOOD -> StateColor.Green.tint
    BackupMarkTone.BACKUP_MARK_TONE_QUIET -> Surface.fill
    BackupMarkTone.BACKUP_MARK_TONE_WORKING -> appAccent("").wash(centraidDark())
    BackupMarkTone.BACKUP_MARK_TONE_URGENT -> StateColor.Red.tint
    else -> StateColor.Amber.tint
}

@Composable
private fun markInk(tone: BackupMarkTone) = when (tone) {
    BackupMarkTone.BACKUP_MARK_TONE_GOOD -> StateColor.Green.text
    BackupMarkTone.BACKUP_MARK_TONE_QUIET -> Surface.meta
    BackupMarkTone.BACKUP_MARK_TONE_WORKING -> appAccent("").text
    BackupMarkTone.BACKUP_MARK_TONE_URGENT -> StateColor.Red.text
    else -> StateColor.Amber.text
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

/** One group: its name over one card of rows. */
@Composable
private fun Group(heading: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (heading.isNotEmpty()) {
            Text(
                heading,
                style = kitTextStyle(KitType.Group),
                color = Surface.meta,
                modifier = Modifier.padding(start = TextEdge, top = 12.dp).semantics { heading() },
            )
        }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card)) { content() }
    }
}

@Composable
private fun RowRule(start: Dp = TileEdge) {
    Box(Modifier.fillMaxWidth().padding(start = start).height(CentraidGeometry.HAIRLINE.dp).background(Surface.line))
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

/** A DEVICE'S OWN PAGE: its row, then the one destructive action behind a confirm (BackupDevice). The SwiftUI twin is `devicePage`. */
@Composable
private fun BackupDevicePageView(model: BackupHomeData, device: BackupDevicePage, onEvent: (BackupHomeEvent) -> Unit, onBack: () -> Unit) {
    val row = device.row ?: return
    val confirming = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
    PushedPage(title = row.label, parentTitle = model.back_label, onBack = onBack, statusLine = { StatusLine(model.status) }) {
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = CentraidGeometry.PAGE_ANDROID_MARGIN.dp)
                .padding(bottom = 24.dp)
                .testTag("backup-device-page"),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card).padding(horizontal = TextEdge, vertical = 14.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (row.held.isNotEmpty() || row.standing.isNotEmpty()) HeldLine(row, centraidType("body"), Surface.ink)
                if (row.backed_up.isNotEmpty()) Sentence(row.backed_up, amber = row.attention)
                if (row.detail.isNotEmpty()) Sentence(row.detail, amber = row.attention)
                row.notes.forEach { note -> Sentence(note, amber = true) }
                if (row.undo_label.isNotEmpty()) {
                    KitTonalButton(label = row.undo_label, modifier = Modifier.fillMaxWidth(), testTag = "backup-undo-" + row.gateway_id) {
                        onEvent(BackupHomeEvent(undo_held = BackupHomeEvent.UndoHeld(gateway_id = row.gateway_id)))
                    }
                }
            }
            if (device.forget_label.isNotEmpty()) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp)
                        .clip(RoundedCornerShape(CardRadius))
                        .background(Surface.card)
                        .clickable(enabled = !device.forgetting) { confirming.value = true }
                        .testTag("backup-forget-" + row.gateway_id),
                    horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (device.forgetting) KitSpinner("")
                    Text(
                        device.forget_label,
                        style = centraidType("body"),
                        color = if (device.forgetting) Surface.meta else StateColor.Red.text,
                    )
                }
            }
        }
    }
    val confirm = device.forget_confirm
    if (confirming.value && confirm != null) {
        org.centraid.android.kit.ConfirmSheet(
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
        horizontalArrangement = Arrangement.spacedBy(TileGap),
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
private fun Destinations(model: BackupHomeData, onEvent: (BackupHomeEvent) -> Unit, onOpen: (Route) -> Unit) {
    model.destinations.forEachIndexed { index, row ->
        val last = index == model.destinations.lastIndex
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
            horizontalArrangement = Arrangement.spacedBy(TileGap),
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
            horizontalArrangement = Arrangement.spacedBy(TileGap),
        ) {
            // ONE ROW PER CLASS (#1209): its own mark, not an app's.
            KitTile(iconKey = row.icon_key, size = 32.dp)
            // THE STATUS UNDER THE NAME at the largest text (#1202): beside it "Photos" broke as "Phot / os".
            val status: @Composable () -> Unit = {
                if (row.status.isNotEmpty()) {
                    Text(
                        unitsJoined(row.status),
                        style = centraidType("annotLabel"),
                        color = if (row.attention) StateColor.Amber.text else Surface.meta,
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
