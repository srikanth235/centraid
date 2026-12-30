package org.centraid.android.room

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import centraid.core.v1.RoomMark
import org.centraid.android.kit.appAccent
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.AlertDialog
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDefaults
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.DatePickerState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import centraid.core.v1.RoomAutosave
import centraid.core.v1.RoomAutosavePhase
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomFieldGroup
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomMoment
import centraid.core.v1.RoomMomentKind
import centraid.core.v1.RoomMoney
import centraid.core.v1.RoomRepeat
import centraid.core.v1.RoomSecret
import centraid.core.v1.RoomTextKind
import centraid.core.v1.RoomToggle
import centraid.core.v1.RoomTone
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.ChoiceStack
import org.centraid.android.kit.HoldGridText
import org.centraid.android.kit.IconKey
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitLink
import org.centraid.android.kit.KitChip
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.NoAutofill
import org.centraid.android.kit.SheetRoom
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.KitSwitch
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.kitBorderedCard
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

/** A field drawn inside the selected row of the list above it ("On a date  Thursday 31 December"). */
internal val LocalChoiceInline = compositionLocalOf<(@Composable () -> Unit)?> { null }

internal val LocalFlatFields = compositionLocalOf { false }
private val LocalRowsCard = compositionLocalOf { false }

private typealias FieldFrame = @Composable (Modifier, @Composable () -> Unit) -> Unit
private val LocalFieldFrame = compositionLocalOf<FieldFrame?> { null }

// A single target owns its row's insets and glyph. The menu still anchors to the inset content.
@Composable
internal fun FieldTarget(tap: Modifier, content: @Composable (Modifier) -> Unit) {
    val frame = LocalFieldFrame.current
    if (frame == null) content(tap) else frame(tap) { content(Modifier) }
}

private fun RoomField.hasSingleTarget(): Boolean {
    if (accessory != null || info_selector_id.isNotEmpty() || inline_with_previous) return false
    return when {
        choice != null -> choice!!.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU && hint.isEmpty()
        toggle != null -> toggle!!.disclosure
        item != null -> item!!.clear_selector_id.isEmpty() && (!item!!.value_at_end || hint.isEmpty())
        file_ != null -> file_!!.clear_selector_id.isEmpty()
        else -> false
    }
}

/** The row's label is spoken, not drawn: a repeated phone or email wears its kind and its value only. */
internal val LocalLabelHidden = compositionLocalOf { false }

/** The field shares one line with another: what was picked alone, or an amount at the line's end. */
internal val LocalOneLine = compositionLocalOf { false }

internal val LocalBareField = compositionLocalOf { false }
/** The form stands every value under its label and draws its amount large. */
internal val LocalStackedFields = compositionLocalOf { false }

/** The field is the last one of its form: its keyboard key is Done, and every field before it has Next. */
internal val LocalLastField = compositionLocalOf { true }

/** The colour the form has chosen: a glyph picker draws its chosen icon in it. */
internal val LocalPickedHue = compositionLocalOf { "" }

@Composable
internal fun RoomFormBlock(
    form: RoomForm,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    bringIntoViewBottomInset: Dp = 0.dp,
) {
    val capture = form.fields.firstOrNull()?.info_selector_id == "capture/info"
    val cards = form.fields.any { it.icon != null }
    Column(
        modifier
            .fillMaxWidth()
            .padding(
                horizontal = when {
                    capture -> 12.dp
                    LocalBlockInSection.current -> 0.dp
                    else -> KitGeometry.GUTTER
                },
            )
            .testTag("block-form"),
        verticalArrangement = Arrangement.spacedBy(if (capture) 0.dp else 12.dp),
    ) {
        val shown: @Composable (Int) -> Unit = { index ->
            val field = form.fields[index]
            val inside = form.fields.getOrNull(index + 1)?.takeIf { it.inline_with_previous }
            CompositionLocalProvider(
                LocalStackedFields provides form.stacked,
                LocalFlatFields provides (capture || cards || LocalRowsCard.current),
                LocalLastField provides (form.repeats.isEmpty() && index == form.fields.lastIndex),
                LocalPickedHue provides (form.fields.firstOrNull { it.preview != null }?.preview?.hue_key ?: ""),
                LocalChoiceInline provides inside?.let { { RoomFieldView(field = it, onTap = onTap, onChange = onChange, bringIntoViewBottomInset = bringIntoViewBottomInset) } },
            ) {
                val isNotes = capture && field.selector_id == "field/capture_notes"
                RoomFieldView(
                    field = field,
                    onTap = onTap,
                    onChange = onChange,
                    modifier = if (isNotes) Modifier.padding(start = captureWords(), bottom = 12.dp) else Modifier,
                    bringIntoViewBottomInset = if (capture) null else bringIntoViewBottomInset,
                )
            }
        }
        val framed: @Composable (Int, FieldFrame) -> Unit = { index, frame ->
            if (form.fields[index].hasSingleTarget() && form.fields.getOrNull(index + 1)?.inline_with_previous != true) {
                CompositionLocalProvider(LocalFieldFrame provides frame) { shown(index) }
            } else {
                frame(Modifier) { shown(index) }
            }
        }
        val lead = if (form.lead == 0) form.fields.size else minOf(form.lead, form.fields.size)
        val lines = form.fields.indices.filterNot { it > 0 && form.fields[it].inline_with_previous }
        val split = rememberLargestText()
        val carded: @Composable (List<Int>) -> Unit = { indices ->
            formRuns(form.fields, indices, split, bare = capture).forEach { run ->
                if (run.carded) {
                    CompositionLocalProvider(LocalRowsCard provides true) {
                        Column(Modifier.fillMaxWidth().kitCard()) {
                            run.indices.forEachField(form) { at, index ->
                                framed(index) { tap, body ->
                                    Box(tap.padding(horizontal = KitGeometry.CARD_INSET, vertical = 6.dp)) { body() }
                                }
                                if (at < run.indices.lastIndex) RoomHairline(startIndent = KitGeometry.CARD_INSET)
                            }
                        }
                    }
                    run.indices.map { form.fields[it] }.filter { it.isAnswered() }.forEach { RoomFieldAnswer(it, onTap) }
                } else {
                    run.indices.forEachField(form) { _, index -> shown(index) }
                }
            }
        }
        if (!cards) {
            carded(lines.filter { it < lead })
        } else {
            iconCards(lines) { form.fields[it].starts_group }.forEach { card ->
                Column(Modifier.fillMaxWidth().kitCard()) {
                    card.forEachField(form) { at, index ->
                        val field = form.fields[index]
                        val inset = if ((field.text != null && !field.text!!.row) || field.moment != null) 10.dp else 2.dp
                        framed(index) { tap, body ->
                            Row(
                                tap.fillMaxWidth().padding(horizontal = 12.dp, vertical = inset),
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                                verticalAlignment = if (field.text?.kind == RoomTextKind.ROOM_TEXT_KIND_PARAGRAPH) Alignment.Top else Alignment.CenterVertically,
                            ) {
                                field.icon?.let {
                                    RoomMarkView(RoomMark(glyph = it), onTap, size = 32.dp)
                                }
                                Box(Modifier.weight(1f)) { body() }
                            }
                        }
                        if (at < card.lastIndex) RoomHairline(startIndent = if (form.fields[card[at + 1]].icon != null) 56.dp else 12.dp)
                    }
                }
            }
        }
        form.repeats.forEach { repeat ->
            RoomRepeatView(repeat = repeat, onTap = onTap, onChange = onChange)
        }
        if (!cards) carded(lines.filter { it >= lead })
        form.autosave?.let { autosave ->
            RoomAutosaveBar(autosave = autosave, onTap = onTap)
        }
        form.explicit?.takeUnless { LocalSaveInHeader.current }?.let { explicit ->
            RoomExplicitSaveBar(explicit = explicit, onTap = onTap)
        }
    }
}

@Composable
private fun List<Int>.forEachField(form: RoomForm, content: @Composable (Int, Int) -> Unit) {
    forEachIndexed { at, index ->
        val selector = form.fields[index].selector_id
        key(if (selector.isEmpty()) index else selector) { content(at, index) }
    }
}

internal fun RoomField.isAnswered(): Boolean = text != null && accessory != null && note.isNotEmpty()

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun RoomFieldAnswer(field: RoomField, onTap: (String) -> Unit) {
    val action = field.accessory ?: return
    androidx.compose.foundation.layout.FlowRow(
        Modifier.fillMaxWidth().padding(horizontal = KitGeometry.CARD_INSET),
        horizontalArrangement = Arrangement.SpaceBetween,
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        KitText(field.note, KitType.Meta, Surface.body, modifier = Modifier.testTag("${field.selector_id}-note"))
        Box(
            Modifier
                .heightIn(min = KitGeometry.ROW_MIN)
                .clickable { onTap(action.selector_id) }
                .testTag(action.selector_id),
            contentAlignment = Alignment.Center,
        ) { KitText(action.label, KitType.Action, Surface.ink) }
    }
}

@Composable
internal fun RoomFieldView(
    field: RoomField,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    bringIntoViewBottomInset: Dp? = 0.dp,
) {
    val accessory = field.accessory
    if (accessory == null || field.isAnswered() || field.secret != null) {
        val body = if (field.isAnswered()) field.copy(note = "") else field
        RoomFieldBody(body, onTap, onChange, modifier, bringIntoViewBottomInset)
        return
    }
    if (field.text == null && field.note.isNotEmpty()) {
        Column(modifier, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            RoomFieldBody(field, onTap, onChange, Modifier, bringIntoViewBottomInset)
            Column(
                Modifier.fillMaxWidth().padding(horizontal = if (LocalRowsCard.current) 0.dp else KitGeometry.CARD_INSET),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitText(field.note, KitType.Meta, StateColor.Amber.text)
                androidx.compose.foundation.layout.Box(
                    Modifier
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .kitBorderedCard(CircleShape)
                        .clickable { onTap(accessory.selector_id) }
                        .padding(horizontal = 14.dp)
                        .testTag(accessory.selector_id),
                    contentAlignment = Alignment.Center,
                ) { KitText(accessory.label, KitType.Action, Surface.ink) }
            }
        }
        return
    }
    Box(modifier) {
        RoomFieldBody(field, onTap, onChange, Modifier, bringIntoViewBottomInset)
        val inset = if (LocalFlatFields.current) Modifier.offset(x = 8.dp) else Modifier.padding(end = 10.dp, bottom = 6.dp)
        Box(Modifier.align(Alignment.BottomEnd).then(inset)) {
            KitLink(
                label = accessory.label,
                onClick = { onTap(accessory.selector_id) },
                modifier = Modifier.testTag(accessory.selector_id),
            )
        }
    }
}

@Composable
private fun RoomFieldBody(
    field: RoomField,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    bringIntoViewBottomInset: Dp? = 0.dp,
) {
    when {
        field.text != null -> RoomTextField(
            field = field,
            text = field.text!!,
            onChange = onChange,
            onTap = onTap,
            modifier = modifier,
            bringIntoViewBottomInset = bringIntoViewBottomInset,
        )
        field.money != null -> RoomMoneyField(
            field = field,
            money = field.money!!,
            onChange = onChange,
            modifier = modifier,
        )
        field.moment != null -> RoomMomentField(
            field = field,
            moment = field.moment!!,
            onChange = onChange,
            modifier = modifier.revealRequestedPicker(field),
        )
        field.choice != null -> Column(modifier.revealRequestedPicker(field), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            RoomChoiceBlock(choice = field.choice!!, onChange = onChange, inForm = true)
            if (field.hint.isNotEmpty()) KitText(field.hint, KitType.Meta, Surface.meta)
        }
        field.toggle?.disclosure == true -> RoomDisclosureField(
            field = field,
            toggle = field.toggle!!,
            onChange = onChange,
            modifier = modifier,
        )
        field.toggle != null -> RoomToggleField(
            field = field,
            toggle = field.toggle!!,
            onChange = onChange,
            modifier = modifier,
        )
        field.item?.value_at_end == true -> Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            RoomValueRow(field, field.item!!.display, onTap)
            if (field.hint.isNotEmpty()) KitText(field.hint, KitType.Meta, Surface.meta)
        }
        field.item != null -> RoomPickField(
            field,
            display = field.item!!.display,
            waiting = field.hint.ifEmpty { field.item!!.noun },
            clearSelector = field.item!!.clear_selector_id,
            onTap,
            modifier,
        )
        field.file_ != null -> RoomPickField(
            field,
            display = field.file_!!.display,
            waiting = field.hint,
            clearSelector = field.file_!!.clear_selector_id,
            onTap,
            modifier,
        )
        field.slider != null -> RoomSliderField(field, field.slider!!, onChange, modifier)
        field.secret != null -> RoomSecretField(
            field = field,
            secret = field.secret!!,
            onTap = onTap,
            onChange = onChange,
            modifier = modifier,
        )
    }
}

@Composable
private fun RoomMoneyField(
    field: RoomField,
    money: RoomMoney,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    val typing = LocalRoomTyping.current
    val controller = remember(field.selector_id) {
        typing?.field(field.selector_id, money.entry, 0L) ?: RoomTextState(money.entry)
    }
    var typed by remember(field.selector_id) { mutableStateOf(controller.value) }
    val focusRequester = remember(field.selector_id) { FocusRequester() }
    LaunchedEffect(field.selector_id, field.focused) {
        if (field.focused) {
            runCatching { focusRequester.requestFocus() }
        }
    }
    val symbol = money.display.filterNot { it.isDigit() || it in ".,-−+ \u00a0\u202f" }.ifEmpty { money.currency }
    val shape = RoundedCornerShape(KitGeometry.RADIUS)
    val oneLine = LocalOneLine.current
    val atLineEnd = oneLine && !rememberLargestText()
    val wide = if (atLineEnd) Modifier.widthIn(min = 72.dp) else Modifier.fillMaxWidth()
    Column(modifier.then(wide).testTag(field.selector_id), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (field.label.isNotEmpty() && !oneLine) {
            KitText(field.label, KitType.Meta, Surface.meta)
        }
        Row(
            wide
                .heightIn(min = KitGeometry.ROW_MIN)
                .pointerInput(field.selector_id) { detectTapGestures { focusRequester.requestFocus() } }
                .then(
                    if (LocalFlatFields.current) Modifier
                    else Modifier
                        .kitBorderedCard(shape, if (field.error.isNotEmpty()) StateColor.Red.text else Surface.border)
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(
                if (symbol.lastOrNull()?.isLetter() == true) 6.dp else 0.dp,
                if (atLineEnd) Alignment.End else Alignment.Start,
            ),
        ) {
            val large = LocalStackedFields.current
            val figure = if (oneLine) KitType.Key else if (large) KitType.Title else KitType.Section
            KitText(symbol, figure, if (large) Surface.ink else Surface.meta)
            BasicTextField(
                value = typed,
                onValueChange = { next ->
                    typed = next
                    controller.onEdit(next)?.let { (text, seq) ->
                        onChange(RoomChange(selector_id = field.selector_id, seq = seq, text = text))
                    }
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                textStyle = kitTextStyle(figure).copy(color = Surface.ink),
                cursorBrush = SolidColor(Surface.ink),
                modifier = (if (atLineEnd) Modifier.width(IntrinsicSize.Min).widthIn(min = CARET_WIDTH) else Modifier.weight(1f))
                    .focusRequester(focusRequester)
                    .testTag("${field.selector_id}-keypad")
                    .semantics { contentDescription = field.label.ifEmpty { money.currency } },
            )
        }
        if (field.error.isNotEmpty()) {
            KitText(field.error, KitType.Meta, StateColor.Red.text)
        }
    }
}

@Composable
private fun Modifier.revealRequestedPicker(field: RoomField): Modifier {
    if (!field.focused) return this
    val reveal = remember(field.selector_id) { BringIntoViewRequester() }
    val focus = remember(field.selector_id) { FocusRequester() }
    LaunchedEffect(reveal) {
        androidx.compose.runtime.withFrameNanos { }
        focus.requestFocus()
        reveal.bringIntoView()
    }
    return bringIntoViewRequester(reveal).focusRequester(focus)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun rememberDayPresses(day: String?, onPick: (String) -> Unit): DatePickerState {
    val calendar = rememberDatePickerState(initialSelectedDateMillis = day?.let { dayFormat().parse(it)?.time })
    LaunchedEffect(day) { calendar.selectedDateMillis = day?.let { dayFormat().parse(it)?.time } }
    val pick by rememberUpdatedState(onPick)
    // Intercept the user's day press, including a second press on the selected day.
    // Observing changes instead would miss a same-day tap and could submit restored state.
    return remember(calendar) {
        object : DatePickerState by calendar {
            override var selectedDateMillis: Long?
                get() = calendar.selectedDateMillis
                set(value) {
                    if (value != null) pick(dayFormat().format(Date(value)))
                }
        }
    }
}

/** The month needs 360 dp of its own, so a narrower card draws it a little smaller. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OpenMonth(day: String?, modifier: Modifier, onPick: (String) -> Unit) {
    val picker = rememberDayPresses(day, onPick)
    HoldGridText {
        BoxWithConstraints(modifier.fillMaxWidth()) {
            val whole = LocalDensity.current
            val fits = (maxWidth / 360.dp).coerceAtMost(1f)
            CompositionLocalProvider(LocalDensity provides Density(whole.density * fits, whole.fontScale)) {
                AccentPickers {
                    DatePicker(
                        state = picker,
                        title = null,
                        headline = null,
                        showModeToggle = false,
                        colors = DatePickerDefaults.colors(containerColor = Color.Transparent),
                    )
                }
            }
        }
    }
}

/** A fact moves just the day. The core preserves a timed reminder's wall clock and zone. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RoomFactDayPicker(label: String, moment: RoomMoment, onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val day = moment.value_.substringBefore('T').takeIf { it.isNotEmpty() }
    val picker = rememberDayPresses(day, onPick)
    AccentPickers {
        DatePickerDialog(
            onDismissRequest = onDismiss,
            confirmButton = {
                if (moment.clearable && day != null) {
                    KitLink(
                        KitWords.REMOVE_DATE,
                        onClick = { onPick("") },
                        modifier = Modifier.heightIn(min = 48.dp).testTag("remove-date"),
                    )
                }
            },
        ) {
            Column {
                val header = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.CARD_INSET, vertical = 12.dp)
                    .semantics(mergeDescendants = true) { heading() }
                if (rememberLargestText()) {
                    Column(header) {
                        KitText(label, KitType.Key, Surface.ink)
                        KitText(moment.display, KitType.Row, Surface.meta)
                    }
                } else {
                    Row(
                        header,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        KitText(label, KitType.Key, Surface.ink)
                        KitText(moment.display, KitType.Row, Surface.meta, Modifier.weight(1f), textAlign = TextAlign.End)
                    }
                }
                DatePicker(
                    state = picker,
                    modifier = Modifier.testTag("fact-calendar"),
                    title = null,
                    headline = null,
                    showModeToggle = false,
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RoomMomentField(
    field: RoomField,
    moment: RoomMoment,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    var seq by remember(field.selector_id) { mutableLongStateOf(0L) }
    var showDate by remember { mutableStateOf(false) }
    var showTime by remember { mutableStateOf(false) }
    var pickedDay by remember(field.selector_id) { mutableStateOf<String?>(null) }
    val large = LocalDensity.current.fontScale >= 1.5f

    val dayTime = moment.kind == RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME
    val initial = moment.value_.ifEmpty { moment.suggested_value }
    val initialDay = initial.take(10).takeIf { it.length == 10 && it[4] == '-' }
    val initialTime = initial.substringAfter('T')
    val valueDay = initialDay.takeIf { moment.value_.isNotEmpty() }
    fun send(value: String) {
        seq += 1L
        onChange(RoomChange(selector_id = field.selector_id, seq = seq, moment = value))
    }

    @Composable
    fun Keys() {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            if (moment.value_.isEmpty()) {
                MomentKey(field.label, moment.display.ifEmpty { KitWords.setMoment(field.label) }, Surface.meta) {
                    if (moment.kind == RoomMomentKind.ROOM_MOMENT_KIND_TIME) showTime = true else showDate = true
                }
            }
            if (moment.month_open) {
                KitText(moment.day_label, KitType.Key, Surface.ink)
            } else if (moment.day_label.isNotEmpty()) {
                MomentKey(field.label, moment.day_label, Surface.ink, Modifier.testTag("${field.selector_id}-day")) {
                    showDate = true
                }
            }
            if (moment.time_label.isNotEmpty()) {
                MomentKey(field.label, moment.time_label, Surface.ink, Modifier.testTag("${field.selector_id}-time")) {
                    showTime = true
                }
            }
            if (moment.clearable && moment.value_.isNotEmpty()) {
                IconKey("X", "${field.label}, ${KitWords.REMOVE_DATE}", "${field.selector_id}-clear", bordered = false) {
                    seq += 1L
                    onChange(RoomChange(selector_id = field.selector_id, seq = seq, moment = ""))
                }
            }
        }
    }

    Column(modifier.fillMaxWidth().testTag(field.selector_id), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (large) {
            KitText(field.label, KitType.Row, Surface.ink)
            Keys()
        } else {
            FlowRow(
                Modifier.fillMaxWidth().heightIn(min = KitGeometry.ROW_MIN),
                horizontalArrangement = Arrangement.SpaceBetween,
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                KitText(field.label, KitType.Row, Surface.ink, Modifier.padding(end = 12.dp))
                Keys()
            }
        }
        if (moment.month_open) {
            OpenMonth(valueDay, Modifier.testTag("${field.selector_id}-month")) { day ->
                send(if (dayTime) "${day}T$initialTime" else day)
            }
        }
        if (field.error.isNotEmpty()) {
            KitText(field.error, KitType.Meta, StateColor.Red.text)
        }
    }

    if (showDate) {
        val state = rememberDatePickerState(initialSelectedDateMillis = initialDay?.let { dayFormat().parse(it)?.time })
        AccentPickers {
        DatePickerDialog(
            onDismissRequest = { showDate = false },
            confirmButton = {
                KitLink(KitWords.DONE, onClick = {
                    showDate = false
                    val day = state.selectedDateMillis?.let { dayFormat().format(Date(it)) }
                    if (dayTime) {
                        // The core refuses a day without a time, so both are sent together.
                        pickedDay = day ?: valueDay
                        showTime = pickedDay != null
                    } else if (day != null) {
                        send(day)
                    }
                })
            },
            dismissButton = {
                KitLink(KitWords.CANCEL, onClick = { showDate = false })
            },
        ) {
            DatePicker(state = state)
        }
        }
    }

    if (showTime) {
        fun closeTimePicker() {
            pickedDay = null
            showTime = false
        }
        val timeState = rememberTimePickerState(
            initialHour = initialTime.take(2).toIntOrNull()?.coerceIn(0, 23) ?: 9,
            initialMinute = initialTime.drop(3).take(2).toIntOrNull()?.coerceIn(0, 59) ?: 0,
            is24Hour = android.text.format.DateFormat.is24HourFormat(LocalContext.current),
        )
        AccentPickers {
            AlertDialog(
                onDismissRequest = ::closeTimePicker,
                confirmButton = {
                    KitLink(KitWords.DONE, onClick = {
                        val hm = "%02d:%02d".format(Locale.ROOT, timeState.hour, timeState.minute)
                        val day = pickedDay ?: valueDay
                        closeTimePicker()
                        send(if (dayTime && day != null) "${day}T$hm" else hm)
                    })
                },
                dismissButton = { KitLink(KitWords.CANCEL, onClick = ::closeTimePicker) },
                title = { KitText(field.label, KitType.Row, Surface.ink) },
                text = { TimePicker(state = timeState) },
                containerColor = Surface.sheet,
            )
        }
    }
}

@Composable
private fun MomentKey(label: String, words: String, ink: Color, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val press = rememberInsetPress()
    Box(
        modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .then(press.button(onClick = onClick))
            .semantics(mergeDescendants = true) { contentDescription = "$label, $words" },
        contentAlignment = Alignment.Center,
    ) {
        KitText(
            words,
            KitType.Row,
            ink,
            press.face(RoundedCornerShape(10.dp))
                .background(Surface.fill)
                .padding(horizontal = 12.dp, vertical = 7.dp),
        )
    }
}

/** Material's pickers default to lavender; they take the app's colour and the shell's neutrals. */
@Composable
private fun AccentPickers(content: @Composable () -> Unit) {
    val accent = appAccent()
    MaterialTheme(
        colorScheme = MaterialTheme.colorScheme.copy(
            primary = accent.fill,
            onPrimary = accent.onFill,
            primaryContainer = Surface.fill,
            onPrimaryContainer = Surface.ink,
            secondaryContainer = Surface.fill,
            onSecondaryContainer = Surface.ink,
            tertiaryContainer = Surface.fill,
            onTertiaryContainer = Surface.ink,
            surfaceContainerHigh = Surface.sheet,
            surfaceContainerHighest = Surface.fill,
            onSurfaceVariant = Surface.body,
            outline = Surface.border,
        ),
        content = content,
    )
}

private fun dayFormat() = SimpleDateFormat("yyyy-MM-dd", Locale.ROOT).apply { timeZone = TimeZone.getTimeZone("UTC") }

@Composable
private fun RoomDisclosureField(
    field: RoomField,
    toggle: RoomToggle,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    var seq by remember(field.selector_id) { mutableLongStateOf(0L) }
    val tap = Modifier.clickable(role = Role.Button) {
        seq += 1L
        onChange(RoomChange(selector_id = field.selector_id, seq = seq, flag = !toggle.on))
    }.testTag(field.selector_id)
    FieldTarget(tap) { press ->
        Row(
            modifier
                .fillMaxWidth()
                .heightIn(min = KitGeometry.ROW_MIN)
                .then(press),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            KitText(field.label, KitType.Row, Surface.ink, Modifier.weight(1f))
            CentraidIcon(if (toggle.on) "ChevronUp" else "ChevronDown", tint = Surface.meta, size = 16.dp)
        }
    }
}

@Composable
private fun RoomToggleField(
    field: RoomField,
    toggle: RoomToggle,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    var seq by remember(field.selector_id) { mutableLongStateOf(0L) }
    Row(
        modifier
            .fillMaxWidth()
            .then(if (LocalFlatFields.current) Modifier else Modifier.kitCard())
            .heightIn(min = KitGeometry.ROW_MIN)
            .then(if (LocalFlatFields.current) Modifier else Modifier.padding(horizontal = KitGeometry.CARD_INSET, vertical = 6.dp))
            .testTag(field.selector_id),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            KitText(field.label, KitType.Row, Surface.ink)
            if (field.hint.isNotEmpty()) {
                KitText(field.hint, KitType.Meta, Surface.meta)
            }
        }
        KitSwitch(
            checked = toggle.on,
            onCheckedChange = { next ->
                seq += 1L
                onChange(RoomChange(selector_id = field.selector_id, seq = seq, flag = next))
            },
            modifier = Modifier.testTag("${field.selector_id}-switch"),
            label = field.label,
        )
    }
}

internal val LABELLED_FIELD_MIN = 54.dp
private val CARET_WIDTH = 2.dp

/** A setting's row: its label, then its value at the end of the line, or under it when they do not fit. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun RoomValueRow(field: RoomField, value: String, onTap: (String) -> Unit) {
    val tap = Modifier.clickable(role = Role.Button) { onTap(field.selector_id) }.testTag(field.selector_id)
    FieldTarget(tap) { press ->
        Row(
            Modifier.fillMaxWidth().heightIn(min = KitGeometry.ROW_MIN).then(press),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FlowRow(
                Modifier.weight(1f),
                horizontalArrangement = Arrangement.SpaceBetween,
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                KitText(field.label, KitType.Row, Surface.ink, Modifier.padding(end = 12.dp))
                KitText(value, KitType.Row, Surface.meta)
            }
            CentraidIcon("ChevronRight", tint = Surface.meta, size = 16.dp)
        }
    }
}

@Composable
private fun RoomPickField(
    field: RoomField,
    display: String,
    waiting: String,
    clearSelector: String,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (LocalOneLine.current) {
        Box(
            modifier
                .fillMaxWidth()
                .heightIn(min = KitGeometry.ROW_MIN)
                .clickable(role = Role.Button) { onTap(field.selector_id) }
                .semantics { contentDescription = "${field.label}, ${display.ifEmpty { waiting }}" }
                .testTag(field.selector_id),
            contentAlignment = Alignment.CenterStart,
        ) {
            KitText(display.ifEmpty { waiting }, KitType.Row, if (display.isEmpty()) Surface.meta else Surface.ink)
        }
        return
    }
    val flat = LocalFlatFields.current
    val tap = Modifier.clickable(role = Role.Button) { onTap(field.selector_id) }.testTag(field.selector_id)
    FieldTarget(tap) { press ->
        Row(
            modifier
                .fillMaxWidth()
                .then(if (flat) Modifier else Modifier.kitCard())
                .heightIn(min = LABELLED_FIELD_MIN)
                .then(press)
                .then(if (flat) Modifier else Modifier.padding(horizontal = KitGeometry.CARD_INSET, vertical = 6.dp)),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                if (field.label.isNotEmpty()) KitText(field.label, KitType.Meta, Surface.meta)
                KitText(display.ifEmpty { waiting }, KitType.Row, if (display.isEmpty()) Surface.meta else Surface.ink)
            }
            if (clearSelector.isNotEmpty() && display.isNotEmpty()) {
                IconKey("X", KitWords.DISMISS, clearSelector, bordered = false) { onTap(clearSelector) }
            } else {
                CentraidIcon("ChevronRight", tint = Surface.meta, size = 16.dp)
            }
        }
    }
}

/** What a secret field shows of the text typed in it. The page and the app's front end it. */
internal class SecretSight(private val lines: Boolean) {
    var shown by mutableStateOf(lines)
        private set
    private var taken = 0L

    fun turn() {
        shown = !shown
    }

    fun left(text: String) {
        shown = lines && text.isEmpty()
    }

    /** The text Rust put in the field itself, once. */
    fun take(secret: RoomSecret, input: WriteOnlySecretInput): String? {
        if (secret.rev <= taken || secret.value_.isEmpty() || secret.accepted_seq < input.lastSubmitted) return null
        taken = secret.rev
        shown = secret.shown
        return secret.value_
    }
}

@Composable
private fun RoomSecretField(
    field: RoomField,
    secret: RoomSecret,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    NoAutofill()
    val input = remember(field.selector_id) { WriteOnlySecretInput(secret.accepted_seq) }
    val sight = remember(field.selector_id) { SecretSight(secret.lines) }
    var text by remember(field.selector_id) { mutableStateOf("") }
    LaunchedEffect(field.selector_id, secret) {
        sight.take(secret, input)?.let { text = it }
        input.acknowledge(secret.accepted_seq)
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { sight.left(text) }
    val shape = RoundedCornerShape(KitGeometry.RADIUS)
    val stacked = rememberLargestText()
    val boxed = Modifier
        .kitBorderedCard(shape)
        .padding(horizontal = 12.dp, vertical = 8.dp)
    val value: @Composable (Modifier) -> Unit = { room ->
        Column(room, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (field.label.isNotEmpty() && !LocalLabelHidden.current) KitText(field.label, KitType.Meta, Surface.meta)
            Box(Modifier.heightIn(min = 32.dp)) {
                RoomSecretInput(field, secret.lines, sight.shown, text) { next ->
                    text = next
                    onChange(RoomChange(selector_id = field.selector_id, seq = input.edit(), text = next))
                }
            }
        }
    }
    val keys: @Composable () -> Unit = {
        if (text.isNotEmpty()) {
            IconKey(
                if (sight.shown) "EyeOff" else "Eye",
                if (sight.shown) KitWords.hide(field.label) else KitWords.reveal(field.label),
                "${field.selector_id}-sight",
                bordered = false,
            ) { sight.turn() }
        } else if (secret.clear_selector_id.isNotEmpty()) {
            IconKey("X", "${KitWords.DELETE} ${field.label}", secret.clear_selector_id, bordered = false) {
                onTap(secret.clear_selector_id)
            }
        }
        field.accessory?.let { accessory ->
            KitLink(
                label = accessory.label,
                onClick = { onTap(accessory.selector_id) },
                modifier = Modifier.testTag(accessory.selector_id),
            )
        }
    }
    Column(modifier.fillMaxWidth().testTag(field.selector_id), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Column(
            Modifier
                .fillMaxWidth()
                .heightIn(min = KitGeometry.ROW_MIN)
                .then(if (LocalFlatFields.current) Modifier else boxed),
        ) {
            if (stacked) {
                value(Modifier.fillMaxWidth())
                Row(verticalAlignment = Alignment.CenterVertically) { keys() }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    value(Modifier.weight(1f))
                    keys()
                }
            }
        }
        if (field.error.isNotEmpty()) {
            KitText(field.error, KitType.Meta, StateColor.Red.text, Modifier.testTag("${field.selector_id}-error"))
        }
    }
}

@Composable
private fun RoomSecretInput(
    field: RoomField,
    lines: Boolean,
    shown: Boolean,
    text: String,
    onText: (String) -> Unit,
) {
    val style = kitTextStyle(KitType.Row).copy(color = Surface.ink)
    if (lines && !shown) {
        Text(
            "••••••••••••",
            style = style,
            modifier = Modifier.semantics { contentDescription = field.label },
        )
        return
    }
    BasicTextField(
        value = text,
        onValueChange = onText,
        singleLine = !lines,
        maxLines = if (lines) 8 else 1,
        keyboardOptions = KeyboardOptions(
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Password,
        ),
        visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
        textStyle = style,
        cursorBrush = SolidColor(Surface.ink),
        decorationBox = { inner ->
            Box {
                if (text.isEmpty() && field.hint.isNotEmpty()) KitText(field.hint, KitType.Row, Surface.meta)
                inner()
            }
        },
        modifier = Modifier
            .fillMaxWidth()
            .semantics { contentDescription = field.label }
            .testTag("${field.selector_id}-secret-input"),
    )
}

/** Counts the edits of one secret field; Rust answers with the newest it took. */
internal class WriteOnlySecretInput(initialAcceptedSeq: Long = 0L) {
    private var sequence = initialAcceptedSeq
    var lastSubmitted = initialAcceptedSeq
        private set

    fun edit(): Long {
        sequence = maxOf(sequence, lastSubmitted) + 1L
        lastSubmitted = sequence
        return sequence
    }

    fun acknowledge(acceptedSeq: Long) {
        if (acceptedSeq > sequence) sequence = acceptedSeq
        if (acceptedSeq > lastSubmitted) lastSubmitted = acceptedSeq
    }
}

@Composable
private fun RoomRepeatView(
    repeat: RoomRepeat,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().testTag(repeat.selector_id.ifEmpty { "block-repeat" }),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (repeat.label.isNotEmpty()) {
            KitText(repeat.label, KitType.Meta, Surface.meta, Modifier.semantics { heading() })
        }
        val stacked = rememberLargestText()
        if (repeat.rows.isNotEmpty()) {
            CompositionLocalProvider(LocalFlatFields provides true, LocalLabelHidden provides true) {
                Column(Modifier.fillMaxWidth().kitCard()) {
                    repeat.rows.forEachIndexed { at, group ->
                        val endsInAmount = group.row && group.fields.lastOrNull()?.money != null
                        CompositionLocalProvider(LocalOneLine provides endsInAmount) {
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = KitGeometry.CARD_INSET, vertical = 6.dp)
                                    .testTag(group.selector_id.ifEmpty { "repeat-row" }),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    if (group.row && group.fields.size >= 2) {
                                        if (stacked) {
                                            RoomFieldView(field = group.fields[0], onTap = onTap, onChange = onChange)
                                            RoomFieldView(field = group.fields[1], onTap = onTap, onChange = onChange)
                                        } else if (endsInAmount) {
                                            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                                                Box(Modifier.weight(1f)) {
                                                    RoomFieldView(field = group.fields[0], onTap = onTap, onChange = onChange)
                                                }
                                                RoomFieldView(field = group.fields[1], onTap = onTap, onChange = onChange)
                                            }
                                        } else {
                                            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                                                Box(Modifier.width(IntrinsicSize.Min)) {
                                                    RoomFieldView(field = group.fields[0], onTap = onTap, onChange = onChange)
                                                }
                                                Box(Modifier.weight(1f)) {
                                                    RoomFieldView(field = group.fields[1], onTap = onTap, onChange = onChange)
                                                }
                                            }
                                        }
                                    }
                                    group.fields.drop(if (group.row) 2 else 0).forEach { field ->
                                        RoomFieldView(field = field, onTap = onTap, onChange = onChange)
                                    }
                                }
                                if (group.remove_selector_id.isNotEmpty()) {
                                    IconKey("X", repeatDeleteLabel(group), group.remove_selector_id, bordered = false) {
                                        onTap(group.remove_selector_id)
                                    }
                                }
                            }
                        }
                        if (at < repeat.rows.lastIndex) RoomHairline(startIndent = KitGeometry.CARD_INSET)
                    }
                }
            }
        }
        if (repeat.note.isNotEmpty()) {
            val tone = if (repeat.note_tone == RoomTone.ROOM_TONE_NEUTRAL) Surface.meta else roomToneColor(repeat.note_tone)
            KitText(repeat.note, KitType.Meta, tone)
        }
        repeat.add?.let { action ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = KitGeometry.ROW_MIN)
                    .then(if (action.quiet) Modifier.clip(CircleShape).border(1.dp, Surface.border, CircleShape) else Modifier)
                    .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
                    .padding(horizontal = KitGeometry.CARD_INSET)
                    .testTag(action.selector_id.ifEmpty { "repeat-add" }),
                horizontalArrangement = if (action.quiet) Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally) else Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CentraidIcon(action.icon.ifEmpty { "Plus" }, tint = Surface.ink, size = 18.dp)
                Text(
                    action.label,
                    style = kitTextStyle(KitType.Action),
                    color = Surface.ink,
                )
            }
        }
    }
}

internal fun RoomAutosave.notSaved(): Boolean = refused ||
    phase == RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_REFUSED ||
    phase == RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_CONFLICT

@Composable
internal fun RoomAutosaveBar(
    autosave: RoomAutosave,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val color = if (autosave.notSaved()) StateColor.Red.text else Surface.meta
    if (autosave.label.isEmpty() && autosave.reload_label.isEmpty()) return
    Row(
        modifier.fillMaxWidth().padding(vertical = 4.dp).testTag("form-autosave"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        KitText(autosave.label, KitType.Meta, color, Modifier.weight(1f))
        if (autosave.reload_label.isNotEmpty() && autosave.reload_selector_id.isNotEmpty()) {
            KitLink(
                label = autosave.reload_label,
                onClick = { onTap(autosave.reload_selector_id) },
                dense = true,
                modifier = Modifier.heightIn(min = 48.dp).testTag(autosave.reload_selector_id),
            )
        }
    }
}

@Composable
private fun RoomExplicitSaveBar(
    explicit: RoomExplicitSave,
    onTap: (String) -> Unit,
) {
    ChoiceStack(Modifier.fillMaxWidth().padding(top = 8.dp).testTag("form-explicit")) {
        InkButton(
            label = explicit.save_label.ifEmpty { KitWords.SAVE },
            enabled = explicit.save_enabled,
            testTag = explicit.save_selector_id.ifEmpty { "form-save" },
            onPress = { onTap(explicit.save_selector_id) },
        )
        if (explicit.cancel_label.isNotEmpty()) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = KitGeometry.ROW_MIN)
                    .clickable { onTap(explicit.cancel_selector_id) }
                    .testTag(explicit.cancel_selector_id.ifEmpty { "form-cancel" })
                    .semantics { role = Role.Button },
                contentAlignment = Alignment.Center,
            ) {
                KitText(explicit.cancel_label, KitType.Key, Surface.ink)
            }
        }
    }
}

internal class FormRun(val carded: Boolean, val indices: List<Int>)

/**
 * THE ONE FORM RULE: fields that are a value under a label stand together in one white card with a
 * hairline between them; a control with a track of its own (segments, colours, icons) stands bare
 * between cards. At the largest text each field is its own card, so no row is cut to fit.
 */
internal fun formRuns(fields: List<RoomField>, lines: List<Int>, split: Boolean, bare: Boolean = false): List<FormRun> {
    if (bare) return listOf(FormRun(carded = false, lines))
    val runs = mutableListOf<Pair<Boolean, MutableList<Int>>>()
    lines.forEach { index ->
        val carded = isCardable(fields[index])
        val last = runs.lastOrNull()
        if (carded && !split && !fields[index].starts_group && last != null && last.first) last.second.add(index) else runs.add(carded to mutableListOf(index))
    }
    return runs.map { FormRun(it.first, it.second) }
}

internal fun isCardable(field: RoomField): Boolean = when {
    field.text != null -> field.text!!.kind != RoomTextKind.ROOM_TEXT_KIND_SEARCH
    field.choice != null -> field.choice!!.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU
    else -> field.money != null || field.moment != null || field.toggle != null ||
        field.item != null || field.file_ != null || field.secret != null || field.slider != null
}

/** The fields' cards: each one that starts a group opens the next. */
internal fun iconCards(lines: List<Int>, startsGroup: (Int) -> Boolean): List<List<Int>> =
    lines.fold(mutableListOf<MutableList<Int>>()) { cards, index ->
        if (cards.isEmpty() || startsGroup(index)) cards.add(mutableListOf())
        cards.last().add(index)
        cards
    }

/** What the X deletes, spoken with it: the kind and the value of its row ("Delete mobile, +44 20 7946 0000"). */
private fun repeatDeleteLabel(group: RoomFieldGroup): String {
    val named = mutableListOf<String>()
    group.fields.forEach { field ->
        val picked = field.choice?.options?.firstOrNull { it.selected }?.label.orEmpty()
        val typed = field.text?.value_.orEmpty().ifEmpty { field.moment?.display.orEmpty() }
        if (picked.isNotEmpty()) named += picked else if (typed.isNotEmpty()) named += typed
    }
    return if (named.isEmpty()) KitWords.DELETE else "${KitWords.DELETE} ${named.joinToString(", ")}"
}
