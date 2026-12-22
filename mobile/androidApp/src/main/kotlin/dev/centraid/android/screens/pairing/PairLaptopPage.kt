package dev.centraid.android.screens.pairing

import androidx.compose.ui.graphics.Color
import dev.centraid.android.R
import androidx.compose.ui.res.colorResource
import dev.centraid.android.kit.CentraidIcon
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.activity.compose.BackHandler
import dev.centraid.android.screens.backup.SetupGuideView
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import centraid.core.v1.CourtyardMark
import dev.centraid.android.kit.CourtyardMarkView
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.kit.kitBorderedCard
import dev.centraid.android.kit.motion
import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.autofill.ContentDataType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDataType
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import centraid.core.v1.PairLaptopEvent
import centraid.core.v1.PairLaptopState
import dev.centraid.android.kit.InkButton
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitSpinner
import dev.centraid.android.kit.NoAutofill
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.TypedText
import dev.centraid.android.kit.KitTonalButton
import dev.centraid.android.screens.words.WordsLink
import dev.centraid.android.screens.words.WordsHead
import dev.centraid.android.screens.words.WordsNotice
import dev.centraid.android.screens.words.WordsPage
import dev.centraid.android.screens.words.revealWhenFocused
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType
import dev.centraid.design.CentraidGeometry

// PAIR WITH A GATEWAY, DRAWN (#1135) — `pair.laptop` as a Rust screen.
//
// **THIS VIEW DECIDES NOTHING.** Every phase, sentence, label and whether a
// control is enabled arrive in the state. What is the view's is what only a
// platform can do: the code field's keystrokes. Scan is an intent Rust turns
// into the `ScanCode` effect (`CodeScanDoor`); what it reads goes back to Rust,
// which pairs at once. The code is spent on first use and expires, so pasting
// is allowed and the screen is not shielded.

/**
 * WAITING/FAILED: the command, the pairing-code field (the hero) and under the primary the quiet
 * scan link; PAIRING: a spinner;
 * PAIRED: the safety number in its 12 groups of 5, to compare with the
 * gateway's terminal; NEEDS_WORDS: the door to the words (`words_label`, the
 * intent `WordsTapped`). [onDone] pops the page once Rust says it is `finished`.
 */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun PairLaptopPage(
    state: PairLaptopState,
    onEvent: (PairLaptopEvent) -> Unit,
    onDone: () -> Unit,
) {
    LaunchedEffect(state.finished) { if (state.finished) onDone() }
    NoAutofill()
    val guide = state.guide
    if (guide != null) {
        val close = { onEvent(PairLaptopEvent(secondary = PairLaptopEvent.Secondary())) }
        BackHandler(onBack = close)
        SetupGuideView(guide, state.secondary_label, close, Modifier.testTag("pair-guide")) { onEvent(PairLaptopEvent(primary = PairLaptopEvent.Primary())) }
        return
    }
    WordsPage(
        testTag = "pair-laptop",
        description = state.accessibility_label,
        closeLabel = state.secondary_label,
        closeTag = "pair-secondary",
        scrollToEndWhen = state.notice.ifEmpty { null },
        onClose = { onEvent(PairLaptopEvent(secondary = PairLaptopEvent.Secondary())) },
        footer = {
            if (state.primary_label.isNotEmpty()) {
                InkButton(label = state.primary_label, enabled = state.primary_enabled, testTag = "pair-primary") {
                    onEvent(PairLaptopEvent(primary = PairLaptopEvent.Primary()))
                }
            }
            if (state.scan_label.isNotEmpty()) {
                WordsLink(state.scan_label, testTag = "pair-scan") {
                    onEvent(PairLaptopEvent(scan = PairLaptopEvent.ScanTapped()))
                }
            }
            if (state.reject_label.isNotEmpty()) {
                WordsLink(state.reject_label, testTag = "pair-mismatch") {
                    onEvent(PairLaptopEvent(mismatched = PairLaptopEvent.Mismatched()))
                }
            }
            if (state.words_label.isNotEmpty()) {
                KitTonalButton(state.words_label, modifier = Modifier.fillMaxWidth(), testTag = "pair-words") {
                    onEvent(PairLaptopEvent(words = PairLaptopEvent.WordsTapped()))
                }
            }
        },
    ) {
        val joined = state.joined
        if (joined != null) {
            PairJoin(joined, state.joined_device)
        } else {
            CentraidIcon(if (state.safety_groups.isEmpty()) "Monitor" else "Check", appAccent("").text, size = 28.dp)
        }
        if (joined != null) {
            WordsHead(state.title, "", centered = true, hero = true)
            if (state.body.isNotEmpty()) Text(state.body, style = kitTextStyle(KitType.Row), color = Surface.body)
        } else {
            WordsHead(state.title, state.body, hero = true)
        }
        if (state.command.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(centraidColor("stage"), RoundedCornerShape(KitGeometry.RADIUS))
                    .padding(16.dp)
                    .testTag("pair-command")
                    .clearAndSetSemantics { contentDescription = state.command },
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val style = centraidType("mono").copy(fontFamily = FontFamily.Monospace)
                Text("$", style = style, color = Color.White.copy(alpha = 0.6f))
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    state.command.split(' ').forEach { token ->
                        BasicText(
                            token,
                            style = style.copy(color = Color.White),
                            maxLines = 1,
                            softWrap = false,
                            autoSize = TextAutoSize.StepBased(minFontSize = style.fontSize * 0.4f, maxFontSize = style.fontSize),
                        )
                    }
                }
            }
        }
        if (state.code_slots > 0) {
            PairCodeField(
                value = state.payload,
                slots = state.code_slots,
                label = state.payload_label,
            ) { text ->
                onEvent(PairLaptopEvent(typed = PairLaptopEvent.PayloadTyped(text = text)))
            }
        }
        if (state.safety_groups.isNotEmpty()) {
            // EVERY DIGIT, IN THE GATEWAY'S OWN GROUPS: the comparison is the
            // member's, so it is drawn to be read, and never shortened. Four
            // groups to a row (PairDevicePaired); the whole number is what a screen
            // reader says.
            Column(
                Modifier
                    .fillMaxWidth()
                    .background(centraidColor("bgSunken"), RoundedCornerShape(KitGeometry.RADIUS))
                    .padding(16.dp)
                    .testTag("pair-safety-number")
                    .semantics { contentDescription = state.safety_number },
                verticalArrangement = Arrangement.spacedBy(8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                if (state.safety_label.isNotEmpty()) {
                    Text(
                        state.safety_label.uppercase(),
                        style = centraidType("eyebrow"),
                        color = centraidColor("textFaint"),
                        modifier = Modifier.clearAndSetSemantics { },
                    )
                }
                // WRAPS, NEVER SHORTENS (#1202): up to four groups to a row (PairDevicePaired), and a flow
                // that moves whole groups to the next row when the width runs out, so at the largest
                // text every group is whole and the number can be compared digit by digit.
                FlowRow(
                    Modifier.clearAndSetSemantics { },
                    horizontalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterHorizontally),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    maxItemsInEachRow = 4,
                ) {
                    state.safety_groups.forEach { group ->
                        Text(
                            group,
                            style = centraidType("title").copy(fontFamily = FontFamily.Monospace),
                            color = centraidColor("text"),
                            softWrap = false,
                        )
                    }
                }
                if (state.safety_hint.isNotEmpty()) {
                    Text(
                        state.safety_hint,
                        style = centraidType("small"),
                        color = centraidColor("textSoft"),
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
        if (state.type_label.isNotEmpty()) {
            WordsLink(state.type_label, testTag = "pair-type") {
                onEvent(PairLaptopEvent(type_instead = PairLaptopEvent.TypeInstead()))
            }
        }
        if (state.setup_label.isNotEmpty()) {
            WordsLink(state.setup_label, testTag = "pair-setup") {
                onEvent(PairLaptopEvent(setup = PairLaptopEvent.SetupTapped()))
            }
        }
        WordsNotice(state.notice)
        if (state.progress.isNotEmpty()) {
            Row(
                Modifier.testTag("pair-progress"),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitSpinner(state.progress)
            }
        }
    }
}

/**
 * PAIRED (`PairDevicePaired`): this phone's mark and the backup device's tile, joined by one line that draws
 * across while room B of the mark lights. Rust sends the mark and the device's name.
 */
@Composable
private fun PairJoin(mark: CourtyardMark, device: String) {
    val reach = remember { Animatable(0f) }
    val draw = motion(tween<Float>(JOIN_LINE_MS, easing = FastOutSlowInEasing))
    LaunchedEffect(Unit) { reach.animateTo(1f, draw) }
    val line = colorResource(R.color.centraid_brand_violet)
    Row(
        Modifier.fillMaxWidth().testTag("pair-joined").semantics(mergeDescendants = true) { },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.Top,
    ) {
        Box(Modifier.size(JOIN_TILE).kitBorderedCard(), contentAlignment = Alignment.Center) {
            CourtyardMarkView(mark, size = 40.dp, appear = true)
        }
        Box(Modifier.padding(top = JOIN_TILE / 2 - 1.dp).width(JOIN_LINE).height(2.dp)) {
            Box(
                Modifier
                    .fillMaxWidth(reach.value)
                    .height(2.dp)
                    .background(line, RoundedCornerShape(1.dp)),
            )
        }
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.size(JOIN_TILE).kitBorderedCard(), contentAlignment = Alignment.Center) {
                CentraidIcon("Monitor", Surface.ink, size = 28.dp)
            }
            if (device.isNotEmpty()) {
                Text(device, style = centraidType("small"), color = Surface.meta, maxLines = 1)
            }
        }
    }
}

private val JOIN_TILE = 72.dp
private val JOIN_LINE = 40.dp
private const val JOIN_LINE_MS = 360

/**
 * THE CODE, THE HERO OF THE PAGE: [slots] cells in two groups with a dash between, drawn over one
 * invisible field that holds the keystrokes, no autocorrect and no autofill. Rust formats what is typed
 * and what is pasted. The keyboard is up as the page opens. Paste is allowed: the code is one-time.
 */
@Composable
private fun PairCodeField(
    value: String,
    slots: Int,
    label: String,
    onEdit: (String) -> Unit,
) {
    val text = remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    val echoes = remember { TypedText(value) }
    echoes.answerFormatted(value, shown = text.value.text)?.let { adopted ->
        text.value = TextFieldValue(adopted, TextRange(adopted.length))
    }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) {
        focus.requestFocus()
        keyboard?.show()
    }
    val symbols = text.value.text.filter { it != '-' }
    BasicTextField(
        value = text.value,
        onValueChange = { next ->
            text.value = next
            if (echoes.edited(next.text)) onEdit(next.text)
        },
        singleLine = true,
        keyboardOptions = KeyboardOptions(
            capitalization = KeyboardCapitalization.Characters,
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Ascii,
            imeAction = ImeAction.Done,
        ),
        textStyle = centraidType("pairCode").copy(color = Color.Transparent),
        cursorBrush = SolidColor(Color.Transparent),
        decorationBox = { field ->
            Row(
                Modifier.fillMaxWidth().clearAndSetSemantics { },
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val next = minOf(symbols.length, slots - 1)
                for (index in 0 until slots) {
                    if (index > 0 && index % 4 == 0) {
                        Text("\u2013", style = centraidType("pairCode"), color = centraidColor("textFaint"))
                    }
                    val active = index == next
                    Box(
                        Modifier
                            .weight(1f)
                            .heightIn(min = 56.dp)
                            .background(Surface.card, RoundedCornerShape(KitGeometry.RADIUS))
                            .border(
                                if (active) 2.dp else KitGeometry.HAIRLINE,
                                if (active) Surface.ink else centraidColor("lineStrong"),
                                RoundedCornerShape(KitGeometry.RADIUS),
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            if (index < symbols.length) symbols[index].toString() else "",
                            style = centraidType("pairCode"),
                            color = Surface.ink,
                        )
                    }
                }
                Box(Modifier.size(1.dp).alpha(0f)) { field() }
            }
        },
        modifier = Modifier
            .fillMaxWidth()
            .focusRequester(focus)
            .revealWhenFocused()
            .testTag("pair-payload")
            .semantics {
                contentDescription = label
                contentDataType = ContentDataType.None
            },
    )
}
