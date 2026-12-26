package org.centraid.android.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** One segment of a [KitSegmented]: the machine's id and word, and whether it is the choice. */
public data class KitSegment(val id: String, val label: String, val selected: Boolean)

/**
 * A SEGMENTED CHOICE (#1173): a few short words on a fill, the chosen one raised on a card. At the
 * largest text the segments stack, so no word is cut. Each segment is `<testTag>-<id>`.
 */
@Composable
public fun KitSegmented(
    segments: List<KitSegment>,
    modifier: Modifier = Modifier,
    testTag: String = "kit-segmented",
    /** Health's four ranges stand two by two at the largest text; every other control stacks. */
    pairs: Boolean = false,
    tinted: Boolean = false,
    onPick: (String) -> Unit,
) {
    val stacked = rememberLargestText()
    Box(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(SEGMENT_TRACK_RADIUS))
            .background(Surface.fill)
            .padding(3.dp)
            .testTag(testTag),
    ) {
        if (stacked && pairs && segments.size == 4) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                segments.chunked(2).forEach { pair ->
                    Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                        pair.forEach { Segment(it, Modifier.weight(1f), testTag, tinted, onPick) }
                    }
                }
            }
        } else if (stacked) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                segments.forEach { Segment(it, Modifier.fillMaxWidth(), testTag, tinted, onPick) }
            }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                segments.forEach { Segment(it, Modifier.weight(1f), testTag, tinted, onPick) }
            }
        }
    }
}

private val SEGMENT_TRACK_RADIUS = 12.dp
private val SEGMENT_RADIUS = 10.dp

@Composable
private fun Segment(segment: KitSegment, modifier: Modifier, testTag: String, tinted: Boolean, onPick: (String) -> Unit) {
    Box(
        modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(SEGMENT_RADIUS))
            .then(if (segment.selected) Modifier.background(Surface.chosen) else Modifier)
            .clickable { onPick(segment.id) }
            .testTag("$testTag-${segment.id}")
            .clearAndSetSemantics {
                contentDescription = segment.label
                role = Role.RadioButton
                selected = segment.selected
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            segment.label,
            style = kitTextStyle(KitType.Row).copy(
                fontWeight = if (segment.selected) FontWeight.SemiBold else FontWeight.Normal,
            ),
            color = if (segment.selected) (if (tinted) appAccent().text else Surface.ink) else Surface.body,
            textAlign = TextAlign.Center,
            maxLines = 2,
            modifier = Modifier.padding(horizontal = 8.dp),
        )
    }
}

/** More than three choices, or words that would wrap, are a row with its value and a menu. */
internal fun choiceNeedsMenu(labels: List<String>, largestText: Boolean): Boolean =
    labels.size > 3 || largestText || labels.any { it.length > CHOICE_WORD_MAX }

private const val CHOICE_WORD_MAX = 12

/** ONE CHOICE CONTROL: a segmented track while it fits, else a row showing the value over a kit menu. */
@Composable
public fun KitChoice(
    segments: List<KitSegment>,
    modifier: Modifier = Modifier,
    testTag: String = "kit-choice",
    onPick: (String) -> Unit,
) {
    if (!choiceNeedsMenu(segments.map { it.label }, rememberLargestText())) {
        KitSegmented(segments, modifier, testTag, onPick = onPick)
        return
    }
    var open by remember { mutableStateOf(false) }
    Box(modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .kitCard()
                .clickable(role = androidx.compose.ui.semantics.Role.Button) { open = true }
                .heightIn(min = KitGeometry.ROW_MIN)
                .padding(horizontal = 16.dp)
                .testTag(testTag),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            KitText(segments.firstOrNull { it.selected }?.label.orEmpty(), KitType.Row, Surface.ink, Modifier.weight(1f))
            CentraidIcon("ChevronDown", tint = Surface.meta, size = 18.dp)
        }
        KitChoiceMenu(expanded = open, onDismissRequest = { open = false }) {
            segments.forEach { segment ->
                KitMenuItem(
                    text = { KitText(segment.label, KitType.Row, Surface.ink) },
                    onClick = {
                        open = false
                        onPick(segment.id)
                    },
                    leadingIcon = { KitMenuCheck(segment.selected) },
                    modifier = Modifier.testTag("$testTag-${segment.id}"),
                )
            }
        }
    }
}
