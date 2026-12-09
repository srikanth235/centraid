package dev.centraid.android.screens.pairing

import androidx.compose.ui.graphics.Color
import dev.centraid.android.kit.CentraidIcon
import androidx.compose.foundation.border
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
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentDataType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDataType
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import centraid.core.v1.PairLaptopEvent
import centraid.core.v1.PairLaptopState
import dev.centraid.android.kit.ChoiceStack
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitSpinner
import dev.centraid.android.kit.NoAutofill
import dev.centraid.android.kit.OutlineButton
import dev.centraid.android.kit.TypedText
import dev.centraid.android.screens.words.WordsControls
import dev.centraid.android.screens.words.WordsHead
import dev.centraid.android.screens.words.WordsNotice
import dev.centraid.android.screens.words.WordsPage
import dev.centraid.android.screens.words.revealWhenFocused
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType

// PAIR WITH A GATEWAY, DRAWN (#1135) — `pair.laptop` as a Rust screen.
//
// **THIS VIEW DECIDES NOTHING.** Every phase, sentence, label and whether a
// control is enabled arrive in the state. What is the view's is what only a
// platform can do: the paste field's keystrokes. Scan is an intent Rust turns
// into the `ScanCode` effect (`CodeScanDoor`); what it reads goes back to Rust,
// which pairs at once. The code is spent on first use and expires, so pasting
// is allowed and the screen is not shielded.

/**
 * WAITING/FAILED: the scan control, then the paste field; PAIRING: a spinner;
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
    WordsPage(testTag = "pair-laptop", description = state.accessibility_label) {
        CentraidIcon("Monitor", centraidColor("text"), size = 32.dp)
        WordsHead(state.title, state.body)
        // THE COMMAND TO RUN, drawn as the terminal line it is (PairDevice).
        if (state.command.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(centraidColor("stage"), RoundedCornerShape(KitGeometry.RADIUS))
                    .padding(16.dp)
                    .testTag("pair-command")
                    .semantics(mergeDescendants = true) { },
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("$", style = centraidType("mono"), color = Color.White.copy(alpha = 0.6f), modifier = Modifier.clearAndSetSemantics { })
                Text(state.command, style = centraidType("mono"), color = Color.White)
            }
        }
        if (state.scan_label.isNotEmpty()) {
            OutlineButton(label = state.scan_label, testTag = "pair-scan", modifier = Modifier.fillMaxWidth()) {
                onEvent(PairLaptopEvent(scan = PairLaptopEvent.ScanTapped()))
            }
        }
        if (state.payload_label.isNotEmpty()) {
            PayloadField(state.payload_label, state.payload) { text ->
                onEvent(PairLaptopEvent(typed = PairLaptopEvent.PayloadTyped(text = text)))
            }
        }
        if (state.safety_groups.isNotEmpty()) {
            // EVERY DIGIT, IN THE GATEWAY'S OWN GROUPS: the comparison is the
            // member's, so it is drawn to be read, and never shortened. Four
            // groups to a row (PairCheck); the whole number is what a screen
            // reader says.
            Column(
                Modifier
                    .fillMaxWidth()
                    .background(centraidColor("bgSunken"), RoundedCornerShape(KitGeometry.RADIUS))
                    .padding(16.dp)
                    .testTag("pair-safety-number")
                    .semantics { contentDescription = state.safety_number },
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (state.safety_label.isNotEmpty()) {
                    Text(
                        state.safety_label,
                        style = centraidType("eyebrow"),
                        color = centraidColor("textFaint"),
                        modifier = Modifier.clearAndSetSemantics { },
                    )
                }
                // WRAPS, NEVER SHORTENS (#1202): up to four groups to a row (PairCheck), and a flow
                // that moves whole groups to the next row when the width runs out, so at the largest
                // text every group is whole and the number can be compared digit by digit.
                FlowRow(
                    Modifier.clearAndSetSemantics { },
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    maxItemsInEachRow = 4,
                ) {
                    state.safety_groups.forEach { group ->
                        Text(group, style = centraidType("title"), color = centraidColor("text"), softWrap = false)
                    }
                }
            }
            if (state.safety_hint.isNotEmpty()) {
                Text(state.safety_hint, style = centraidType("small"), color = centraidColor("textSoft"))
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
        // THE WORDS DOOR AND THE PRIMARY ARE ALTERNATIVES: one stack.
        ChoiceStack {
            WordsControls(
                primary = state.primary_label,
                primaryEnabled = state.primary_enabled,
                secondary = state.secondary_label,
                prefix = "pair",
                onPrimary = { onEvent(PairLaptopEvent(primary = PairLaptopEvent.Primary())) },
                onSecondary = { onEvent(PairLaptopEvent(secondary = PairLaptopEvent.Secondary())) },
            )
            if (state.words_label.isNotEmpty()) {
                OutlineButton(label = state.words_label, testTag = "pair-words") {
                    onEvent(PairLaptopEvent(words = PairLaptopEvent.WordsTapped()))
                }
            }
        }
    }
}

/**
 * THE CODE'S PASTE FIELD: a few monospaced lines, no autocorrect, no capitals,
 * and no autofill. Paste is allowed: the code is one-time.
 */
@Composable
private fun PayloadField(label: String, value: String, onEdit: (String) -> Unit) {
    val text = remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    val echoes = remember { TypedText(value) }
    // A pairing payload is opaque, including its whitespace. Keep the entire local
    // TextFieldValue (caret/composition too) for every echo, unlike recovery-phrase cells
    // whose spaces deliberately spread words. Only a genuinely new machine value replaces it.
    echoes.answer(value, shown = text.value.text)?.let { adopted ->
        text.value = TextFieldValue(adopted, TextRange(adopted.length))
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, style = centraidType("small"), color = centraidColor("textSoft"), modifier = Modifier.clearAndSetSemantics { })
        Box(
            Modifier
                .fillMaxWidth()
                .heightIn(min = KitGeometry.ROW_MIN)
                .border(KitGeometry.HAIRLINE, centraidColor("lineStrong"), RoundedCornerShape(KitGeometry.RADIUS))
                .padding(10.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            BasicTextField(
                value = text.value,
                onValueChange = { next ->
                    text.value = next
                    if (echoes.edited(next.text)) onEdit(next.text)
                },
                minLines = 2,
                maxLines = 5,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    keyboardType = KeyboardType.Ascii,
                    imeAction = ImeAction.Default,
                ),
                textStyle = centraidType("mono").copy(color = centraidColor("text")),
                cursorBrush = SolidColor(centraidColor("text")),
                modifier = Modifier
                    .fillMaxWidth()
                    .revealWhenFocused()
                    .testTag("pair-payload")
                    .semantics {
                        contentDescription = label
                        contentDataType = ContentDataType.None
                    },
            )
        }
    }
}
