package org.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.ParagraphStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomField
import centraid.core.v1.RoomMade
import centraid.core.v1.RoomSlider
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitCard
import kotlin.math.roundToInt

@Composable
internal fun RoomMadeBlock(made: RoomMade, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier
            .padding(horizontal = KitGeometry.GUTTER)
            .padding(top = 6.dp)
            .fillMaxWidth()
            .kitCard()
            .padding(start = 16.dp, end = 16.dp, top = 22.dp, bottom = 14.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BoxWithConstraints(Modifier.fillMaxWidth().heightIn(min = 74.dp), contentAlignment = Alignment.Center) {
            val style = LocalTextStyle.current.copy(
                color = Surface.ink,
                fontSize = if (made.large) 34.sp else 24.sp,
                lineHeight = if (made.large) 48.sp else 34.sp,
                fontWeight = FontWeight.Medium,
                fontFamily = FontFamily.Monospace,
                textAlign = TextAlign.Center,
            )
            val value = if (made.large || ('\u200B' !in made.text && ' ' !in made.text)) {
                AnnotatedString(made.text)
            } else {
                val measure = rememberTextMeasurer(cacheSize = 0)
                val width = constraints.maxWidth
                remember(made.text, style, width, measure) {
                    phraseLines(made.text) { measure.measure(it, style, softWrap = false).size.width <= width }
                }
            }
            Text(value, style = style, modifier = Modifier.testTag("made/value"))
        }
        made.again?.let { again ->
            Row(
                Modifier
                    .heightIn(min = KitGeometry.ROW_MIN)
                    .clickable(role = Role.Button) { onTap(again.selector_id) }
                    .padding(horizontal = 14.dp)
                    .testTag(again.selector_id),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CentraidIcon(iconKey = again.icon, tint = Surface.ink, size = 18.dp)
                KitText(again.label, KitType.Action, Surface.ink)
            }
        }
    }
}

private fun phraseLines(drawn: String, fits: (String) -> Boolean): AnnotatedString = buildAnnotatedString {
    val boundary = if ('\u200B' in drawn) '\u200B' else ' '
    val words = drawn.split(boundary)
    var line = ""
    words.forEachIndexed { index, word ->
        val part = if (boundary == ' ' && index < words.lastIndex) "$word " else word
        if (line.isNotEmpty() && !fits(line + part)) {
            withStyle(ParagraphStyle()) { append(line) }
            line = ""
        }
        line += part
    }
    append(line)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RoomSliderField(
    field: RoomField,
    slider: RoomSlider,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    var seq by remember(field.selector_id) { mutableLongStateOf(0L) }
    var at by remember(field.selector_id) { mutableFloatStateOf(slider.value_.toFloat()) }
    LaunchedEffect(slider.value_) { at = slider.value_.toFloat() }
    val least = slider.least.toFloat()
    val most = maxOf(slider.most, slider.least + 1).toFloat()
    val chosen = at.roundToInt()
    Column(
        modifier
            .fillMaxWidth()
            .then(if (LocalFlatFields.current) Modifier else Modifier.kitCard().padding(horizontal = KitGeometry.CARD_INSET))
            .padding(vertical = 6.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().clearAndSetSemantics { },
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            KitText(field.label, KitType.Row, Surface.ink)
            KitText("$chosen", KitType.Row, Surface.meta)
        }
        Slider(
            value = at,
            onValueChange = { next ->
                at = next.roundToInt().toFloat()
                if (at.toLong() != chosen.toLong()) {
                    seq += 1L
                    onChange(RoomChange(selector_id = field.selector_id, seq = seq, integer = at.toLong()))
                }
            },
            valueRange = least..most,
            steps = (most - least).toInt() - 1,
            thumb = {
                Box(
                    Modifier
                        .size(28.dp)
                        .background(Color.White, CircleShape)
                        .border(1.dp, Surface.border, CircleShape),
                )
            },
            track = {
                val fill = appAccent().fill
                val rail = Surface.border
                val mirrored = LocalLayoutDirection.current == LayoutDirection.Rtl
                Canvas(Modifier.fillMaxWidth().height(4.dp)) {
                    val y = size.height / 2f
                    val part = size.width * (at - least) / (most - least)
                    val from = if (mirrored) size.width else 0f
                    val to = if (mirrored) size.width - part else part
                    drawLine(rail, Offset(0f, y), Offset(size.width, y), size.height, StrokeCap.Round)
                    drawLine(fill, Offset(from, y), Offset(to, y), size.height, StrokeCap.Round)
                }
            },
            modifier = Modifier
                .semantics {
                    contentDescription = field.label
                    stateDescription = "$chosen"
                }
                .testTag(field.selector_id),
        )
    }
}
