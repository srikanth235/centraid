package org.centraid.android.screens.words

import centraid.core.v1.WordsDismissed
import org.centraid.android.kit.SecureWindow
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentDataType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDataType
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import centraid.core.v1.PairLaptopEvent
import centraid.core.v1.PairLaptopState
import centraid.core.v1.WordsPrimary
import centraid.core.v1.WordsSaveCancelled
import centraid.core.v1.WordsSaveConfirmed
import centraid.core.v1.WordsSaveCopy
import centraid.core.v1.WordsSecondary
import centraid.core.v1.WordsShowEvent
import centraid.core.v1.WordsShowState
import org.centraid.android.kit.ChoiceStack
import org.centraid.android.kit.ConfirmSheet
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitTonalButton
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitSpinner
import org.centraid.android.kit.NoAutofill
import org.centraid.android.kit.OutlineButton
import org.centraid.android.kit.Surface
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidType
import org.centraid.android.kit.RowSkeleton

// THE MORE SHEET'S TWO CUSTODY SCREENS, DRAWN (#1047 E6): `words.show`
// (`WordsShowBridge`) and `pair.laptop` (`PairLaptopBridge`). The Android twins
// of iOS `WordsShowView` and `PairLaptopView`.
//
// **THESE VIEWS DECIDE NOTHING.** Every phase, sentence, label and whether a
// control is enabled arrive in the state. What is theirs is what only a
// platform can do: the owner check behind words.show's ASK primary
// ([ownerCheck]), and the camera behind pair.laptop's `ScanTapped`
// ([PairScanner], raised by the `ScanCode` effect). The capture duty for the
// shown words is [SecureWindow]'s (FLAG_SECURE while `secure`); a
// shown word is plain `Text` with no `SelectionContainer`, so it cannot be
// copied.

// ---------------------------------------------------------------------------
// words.show — the 24 words again, from the More sheet
// ---------------------------------------------------------------------------

/**
 * The owner check is Rust's (the generic `OwnerCheck` effect, which the screen
 * effects perform) and is up as the page opens; after a refused or cancelled one ASK is drawn with
 * why and a key that raises it again. A copy is a file, behind one warning; no word is shared.
 */
@Composable
internal fun WordsShowScreen(
    state: WordsShowState,
    onEvent: (WordsShowEvent) -> Unit,
    onDone: () -> Unit,
) {
    WordsLifecycle(state.finished, onDone) { onEvent(WordsShowEvent(dismissed = WordsDismissed())) }

    SecureWindow(state.secure)
    NoAutofill()
    WordsPage(
        testTag = "words-show",
        description = state.accessibility_label,
        closeLabel = state.secondary_label,
        closeTag = "words-show-secondary",
        onClose = { onEvent(WordsShowEvent(secondary = WordsSecondary())) },
        footer = {
            if (state.save_label.isNotEmpty() && state.words.isNotEmpty()) {
                KitTonalButton(state.save_label, modifier = Modifier.fillMaxWidth(), testTag = "words-save-copy", iconKey = "Download") {
                    onEvent(WordsShowEvent(save_copy = WordsSaveCopy()))
                }
            }
            if (state.primary_label.isNotEmpty()) {
                InkButton(label = state.primary_label, testTag = "words-show-primary") {
                    onEvent(WordsShowEvent(primary = WordsPrimary()))
                }
            }
        },
    ) {
        WordsHead(state.title, state.body, large = true)
        if (state.words.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ShownWords(state.words, state.groups)
                if (state.beside_words.isNotEmpty()) {
                    Text(
                        state.beside_words,
                        style = kitTextStyle(KitType.Meta),
                        color = Surface.meta,
                        modifier = Modifier.testTag("words-beside"),
                    )
                }
            }
        }
        state.save_confirm?.let { asked ->
            ConfirmSheet(
                confirm = asked,
                onConfirm = { onEvent(WordsShowEvent(save_confirmed = WordsSaveConfirmed())) },
                onDismiss = { onEvent(WordsShowEvent(save_cancelled = WordsSaveCancelled())) },
            )
        }
        WordsNotice(state.notice)
        if (state.phase == WordsShowState.Phase.PHASE_LOADING) {
            Box(Modifier.fillMaxWidth().testTag("words-show-loading"), contentAlignment = Alignment.Center) {
                RowSkeleton(rows = 2, meta = false)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// pair.laptop — pair this phone's vault with the member's laptop
// ---------------------------------------------------------------------------

