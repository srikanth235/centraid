package org.centraid.android.kit

import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.indication
import androidx.compose.runtime.remember
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.luminance
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.centraid.android.theme.LocalCentraidTokens
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidType

/** A radius off the token scale (`sm`, `pill`, ...). A literal radius is a finding. */
@Composable
private fun controlRadius(name: String) =
    RoundedCornerShape((LocalCentraidTokens.current.radii[name] ?: 0).dp)

/**
 * A CHIP: a filter or a choice among several. A capsule 32dp tall inside a 44dp
 * target, so the thumb has room and the page does not look like a toolbar.
 *
 * SELECTED IS NEVER ACCENT. Accent is the ink button's alone ("the one thing to
 * do"); a chosen filter is a place, not an act, so it is said by a `bgSunken`
 * ground, a `lineStrong` edge and the `smallStrong` step of the label.
 * Unselected sits on `bg` with a `line` edge in `textSoft`. A disabled chip
 * goes to the `textDisabled` ink on the leaf, never a faded container.
 *
 * [count] is the optional figure after the label (`annotLabel`, `textFaint`);
 * [chevron] marks a chip that opens a menu or a sheet instead of toggling.
 */
@Composable
public fun KitChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    count: String = "",
    chevron: Boolean = false,
    enabled: Boolean = true,
) {
    val shape = controlRadius("pill")
    val ink = when {
        !enabled -> centraidColor("textDisabled")
        selected -> appAccent().onFill
        else -> centraidColor("textSoft")
    }
    val fill = if (selected && enabled) appAccent().fill else centraidColor("bg")
    val edge = if (selected && enabled) fill else centraidColor("line")
    val interaction = remember { MutableInteractionSource() }
    Box(
        modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(shape)
            .clickable(interactionSource = interaction, indication = null, enabled = enabled, onClick = onClick)
            .semantics(mergeDescendants = true) {
                role = Role.Button
                this.selected = selected
            },
        contentAlignment = Alignment.Center,
    ) {
        Row(
            Modifier
                .heightIn(min = 32.dp)
                .clip(shape)
                .background(fill, shape)
                .indication(interaction, if (selected) filledHighlight() else LocalIndication.current)
                .border(KitGeometry.HAIRLINE, edge, shape)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                label,
                style = centraidType(if (selected) "smallStrong" else "small"),
                color = ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (count.isNotEmpty()) {
                Text(
                    count,
                    style = centraidType("annotLabel"),
                    color = if (selected) ink else if (enabled) centraidColor("textFaint") else centraidColor("textDisabled"),
                    maxLines = 1,
                )
            }
            if (chevron) {
                CentraidIcon(iconKey = "ChevronDown", tint = ink, size = 10.dp)
            }
        }
    }
}

@Composable
public fun KitSegmented(
    options: List<Pair<String, String>>,
    selected: String,
    onSelect: (String) -> Unit,
    modifier: Modifier = Modifier,
    tinted: Boolean = false,
) {
    val track = RoundedCornerShape(12.dp)
    val chip = RoundedCornerShape(10.dp)
    Row(
        modifier
            .fillMaxWidth()
            .background(Surface.fill, track)
            .padding(3.dp)
            .semantics { role = Role.Tab },
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        options.forEach { (key, label) ->
            val lit = key == selected
            Box(
                Modifier
                    .weight(1f)
                    .heightIn(min = 40.dp)
                    .clip(chip)
                    .background(if (lit) Surface.chosen else androidx.compose.ui.graphics.Color.Transparent)
                    .clickable(onClick = { onSelect(key) })
                    .padding(horizontal = 6.dp)
                    .testTag("kit-segment-$key")
                    .semantics {
                        role = Role.Tab
                        this.selected = lit
                    },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label,
                    style = kitTextStyle(KitType.Row).copy(fontWeight = if (lit) FontWeight.SemiBold else FontWeight.Normal),
                    color = if (lit) (if (tinted) appAccent().text else Surface.ink) else Surface.body,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

/**
 * A LINK: a verb that reads as words. `link` ink, no border, no fill. A 44dp
 * target always; `annotLabelOn` inside a dense row, the `Action` rung standing
 * alone. Press feedback is the platform default, as on a section header's verb.
 */
@Composable
public fun KitLink(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    dense: Boolean = false,
    enabled: Boolean = true,
    destructive: Boolean = false,
) {
    Box(
        modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .widthIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(KitGeometry.RADIUS))
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 8.dp)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            style = if (dense) centraidType("annotLabelOn") else kitTextStyle(KitType.Action),
            // A LINK IS THE APP'S OWN COLOUR where an app's place states one; the shell's links keep the link ink.
            color = if (destructive) StateColor.Red.text else if (enabled) linkInk() else centraidColor("textDisabled"),
        )
    }
}

/** The ink of a link: ink in every app and in the shell. */
@Composable
internal fun linkInk(): Color = Surface.ink

/**
 * A CHECK BOX: a 20dp box (`sm` radius) in a 44dp target. Off is a 1.5dp
 * `lineStrong` outline; on is an `accent` fill with an `onAccent` check.
 * [label] is the whole spoken description (the box says nothing itself).
 */
@Composable
public fun KitCheckBox(
    checked: Boolean,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = controlRadius("sm")
    Box(
        modifier
            .size(KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(KitGeometry.RADIUS))
            .clickable(onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Checkbox
                toggleableState = if (checked) ToggleableState.On else ToggleableState.Off
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size(20.dp)
                .clip(shape)
                .then(
                    if (checked) {
                        Modifier.background(centraidColor("accent"), shape)
                    } else {
                        Modifier.border(1.5.dp, centraidColor("lineStrong"), shape)
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                CentraidIcon(iconKey = "Check", tint = centraidColor("onAccent"), size = 14.dp)
            }
        }
    }
}

/**
 * THE SWITCH AS THE BOARDS DRAW IT: a 50 by 30 pill, the ink when on and a grey track (3:1 against the
 * card) when off. The knob is the on-accent colour on the ink and white on the grey. The hit area is 48dp tall; TalkBack reads a switch.
 */
@Composable
public fun KitSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    label: String = "",
) {
    val dark = Surface.ink.luminance() > 0.5f
    val track = if (checked) appAccent("").fill else centraidColor(if (dark) "textFaint" else "textGhost")
    Box(
        modifier
            .size(width = 50.dp, height = 48.dp)
            .then(if (label.isEmpty()) Modifier else Modifier.semantics { contentDescription = label })
            .then(
                if (onCheckedChange == null) Modifier
                else Modifier.toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange),
            )
            .alpha(if (enabled) 1f else 0.4f),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.size(width = 50.dp, height = 30.dp).clip(RoundedCornerShape(15.dp)).background(track),
            contentAlignment = if (checked) Alignment.CenterEnd else Alignment.CenterStart,
        ) {
            Box(Modifier.padding(2.dp).size(26.dp).clip(CircleShape).background(if (checked) appAccent("").onFill else Color.White))
        }
    }
}

/**
 * A WRITE OR A TRANSFER IN FLIGHT: a 20dp ring (2dp stroke) in `textSoft`, with
 * an optional [label] beside it in `small` `textSoft`. Loading a screen is a
 * skeleton (`ReadState`) — a spinner cannot say what shape is coming, so it is
 * reserved for work with no shape to draw: a save running, a download starting.
 * [label] is also the content description; a bare ring says nothing to
 * TalkBack, so it is named.
 */
@Composable
public fun KitSpinner(label: String = "", modifier: Modifier = Modifier) {
    SpinnerRow(label, modifier, ring = "textSoft", words = "textSoft")
}

@Composable
private fun SpinnerRow(label: String, modifier: Modifier, ring: String, words: String) {
    Row(
        modifier.clearAndSetSemantics { if (label.isNotEmpty()) contentDescription = label },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        CircularProgressIndicator(
            modifier = Modifier.size(20.dp),
            strokeWidth = 2.dp,
            color = centraidColor(ring),
            trackColor = androidx.compose.ui.graphics.Color.Transparent,
        )
        if (label.isNotEmpty()) {
            Text(label, style = centraidType("small"), color = centraidColor(words))
        }
    }
}

/**
 * HOW FAR A TRANSFER HAS GOT, WHEN ANYONE CAN SAY: a 2dp rule on the `sm` rung,
 * `accent` on `bgSunken`. [fraction] is clamped to 0..1; when nobody can say
 * how far, draw [KitSpinner], never a bar stuck at zero. [ink] re-inks the
 * fill for a bar that sits in a status line (`textSoft`), where accent would
 * make a quiet line shout; [onStage] re-inks the whole bar for the photo stage
 * (`onStage` on `onStageSoft`).
 */
@Composable
public fun KitProgressBar(
    /** What is under way, for a screen reader: the words the bar stands under. */
    label: String,
    fraction: Float,
    modifier: Modifier = Modifier,
    ink: String = "accent",
    onStage: Boolean = false,
    /** A fill that is no token (a bar in a state colour), over [ink]. */
    fill: Color? = null,
    /** 2dp is the rule of a progress line; a status card's bar (Backup's run) is 6dp. */
    height: Dp = 2.dp,
) {
    val clamped = fraction.coerceIn(0f, 1f)
    val shape = controlRadius("sm")
    Box(
        modifier
            .fillMaxWidth()
            .height(height)
            .clip(shape)
            .background(centraidColor(if (onStage) "onStageSoft" else "bgSunken"))
            .semantics {
                contentDescription = label
                progressBarRangeInfo = ProgressBarRangeInfo(clamped, 0f..1f)
            },
    ) {
        Box(
            Modifier
                .fillMaxHeight()
                .fillMaxWidth(clamped)
                .background(fill ?: centraidColor(if (onStage) "onStage" else ink)),
        )
    }
}

/**
 * THE STAGE'S ICON KEY: a 44dp target around a 24dp glyph in `onStage`, with no
 * plate — it floats over a photograph, where a plate would be a second ground.
 * Disabled goes to `onStageSoft` on the glyph (never a faded container) and the
 * key is still drawn. Press feedback is the platform default, as on [KitLink];
 * [label] is the whole spoken description.
 */
@Composable
public fun StageKey(
    iconKey: String,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** A toggle that is on is drawn solid and announced as selected. */
    on: Boolean = false,
    /** The label is drawn under the mark (a trashed photograph's Restore and Delete forever). */
    showLabel: Boolean = false,
    destructive: Boolean = false,
    /** On the light viewer page: the page's ink and the app's text colour, not the stage's. */
    light: Boolean = false,
    /** Fill the glyph while [on]; a glyph with a mark inside it (Info's i) is lit by its ink and plate, not filled. */
    solid: Boolean = on,
) {
    // A LIT TOGGLE (the favourite) wears the app's colour, never amber: amber only means a state.
    val ink = if (enabled && on && !destructive) {
        if (light) appAccent("photos").text else appAccent("photos").tile
    } else if (light) {
        if (!enabled) Surface.meta else if (destructive) centraidColor("net") else Surface.ink
    } else {
        centraidColor(if (!enabled) "onStageSoft" else if (destructive) "net" else "onStage")
    }
    Column(
        modifier
            .defaultMinSize(minWidth = KitGeometry.ROW_MIN, minHeight = KitGeometry.ROW_MIN)
            .clip(controlRadius("pill"))
            .clickable(enabled = enabled, onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
                selected = on
                if (!enabled) disabled()
            },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        CentraidIcon(iconKey = iconKey, tint = ink, size = 24.dp, solid = solid)
        if (showLabel) Text(text = label, color = ink, style = centraidType("small"), maxLines = 1)
    }
}

/**
 * A WORD ON THE STAGE ("Leave", "Load the original"): `onStage` ink on the
 * stage's ground, no plate, a 44dp target. [KitLink] is `link` ink, which is
 * paper's and does not read over a photograph; this is its stage twin, as
 * [StageKey] is [IconKey]'s.
 * The light viewer passes [light] to use the page's ink.
 */
@Composable
public fun StageVerb(label: String, onClick: () -> Unit, modifier: Modifier = Modifier, light: Boolean = false) {
    Box(
        modifier
            .defaultMinSize(minWidth = 44.dp, minHeight = 44.dp)
            .clip(controlRadius("pill"))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Text(text = label, color = if (light) Surface.ink else centraidColor("onStage"), style = centraidType("smallStrong"))
    }
}
