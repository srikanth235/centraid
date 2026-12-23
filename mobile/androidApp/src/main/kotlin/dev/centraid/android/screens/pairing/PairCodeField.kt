package dev.centraid.android.screens.pairing

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDataType
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.TypedText
import dev.centraid.android.screens.words.revealWhenFocused
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType

/**
 * THE CODE, THE HERO OF THE PAGE: [slots] cells in two groups with a dash between, drawn over one
 * invisible field that holds the keystrokes, no autocorrect and no autofill. Rust formats what is typed
 * and what is pasted. With [autofocus] the keyboard is up as the page opens. Paste is allowed: the code is one-time.
 */
@Composable
internal fun PairCodeField(
    value: String,
    slots: Int,
    label: String,
    enabled: Boolean = true,
    autofocus: Boolean = true,
    testTag: String = "pair-payload",
    onEdit: (String) -> Unit,
) {
    val text = remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    val echoes = remember { TypedText(value) }
    echoes.answerCode(value, shown = text.value.text, slots = slots)?.let { adopted ->
        text.value = TextFieldValue(adopted, TextRange(adopted.length))
    }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(autofocus) {
        if (!autofocus) return@LaunchedEffect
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
        enabled = enabled,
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
            .testTag(testTag)
            .semantics {
                contentDescription = label
                contentDataType = ContentDataType.None
            },
    )
}
