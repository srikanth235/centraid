package org.centraid.android.room

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomIntro
import centraid.core.v1.RoomIntroPoint
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.CentraidMark
import org.centraid.android.kit.CourtyardMarkView
import org.centraid.android.kit.launchTarget
import org.centraid.android.kit.kitBorderedCard
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationFootPadding

private class IntroSpacing(
    val mark: Dp,
    val top: Dp,
    val title: Dp,
    val body: Dp,
    val card: Dp,
    val point: Dp,
    val foot: Dp,
    val verb: Dp,
    val bottom: Dp,
)

private val ROOMY = IntroSpacing(mark = 72.dp, top = 24.dp, title = 22.dp, body = 10.dp, card = 30.dp, point = 13.dp, foot = 32.dp, verb = 10.dp, bottom = 24.dp)
private val COMPACT = IntroSpacing(mark = 56.dp, top = 16.dp, title = 16.dp, body = 8.dp, card = 20.dp, point = 9.dp, foot = 16.dp, verb = 4.dp, bottom = 0.dp)

private val POINT_GLYPH = 30.dp

/** A whole first page (`PartIntro`): mark, title, sentence, points in one card, and the pill with its quiet verb at the foot. */
@Composable
internal fun RoomIntroBlock(intro: RoomIntro, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    var overflows by remember(LocalConfiguration.current) { mutableStateOf(false) }
    val spacing = if (overflows) COMPACT else ROOMY
    val scroll = rememberScrollState()
    LaunchedEffect(scroll.maxValue) {
        if (scroll.maxValue in 1 until Int.MAX_VALUE) overflows = true
    }
    Column(
        modifier
            .fillMaxWidth()
            .navigationFootPadding()
            .padding(start = 24.dp, end = 24.dp, top = spacing.top, bottom = spacing.bottom)
            .testTag("block-intro"),
        horizontalAlignment = Alignment.Start,
    ) {
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll)) {
            Box(
                Modifier
                    .launchTarget(hidden = true)
                    .semantics { contentDescription = "Centraid" },
            ) {
                CentraidMark(size = spacing.mark)
            }
            Text(
                intro.title,
                style = kitTextStyle(KitType.Title),
                color = Surface.ink,
                modifier = Modifier
                    .padding(top = spacing.title)
                    .semantics { heading() },
            )
            if (intro.body.isNotEmpty()) {
                Text(
                    intro.body,
                    style = kitTextStyle(KitType.Row),
                    color = Surface.body,
                    modifier = Modifier.padding(top = spacing.body),
                )
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(top = spacing.card)
                    .kitBorderedCard(),
            ) {
                intro.points.forEachIndexed { at, point ->
                    if (at > 0) RoomHairline(startIndent = POINT_INDENT)
                    val page = intro.primary?.selector_id?.substringBeforeLast('/') ?: "intro"
                    IntroPoint(point, spacing.point, Modifier.testTag("$page/point/$at"))
                }
            }
        }
        Spacer(Modifier.height(spacing.foot))
        intro.primary?.let { action ->
            InkButton(
                label = action.label,
                testTag = action.selector_id,
                modifier = Modifier.fillMaxWidth(),
                onPress = { onTap(action.selector_id) },
            )
        }
        intro.secondary?.let { action ->
            Box(
                Modifier
                    .padding(top = spacing.verb)
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .clickable { onTap(action.selector_id) }
                    .testTag(action.selector_id),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    action.label,
                    style = kitTextStyle(KitType.Key),
                    color = Surface.ink,
                )
            }
        }
    }
}

private val POINT_INDENT = 60.dp

@Composable
private fun IntroPoint(point: RoomIntroPoint, vertical: Dp, modifier: Modifier) {
    Row(
        modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = vertical),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(POINT_GLYPH).clearAndSetSemantics { }, contentAlignment = Alignment.Center) {
            val mark = point.glyph?.mark
            if (mark != null) {
                CourtyardMarkView(mark, size = POINT_GLYPH)
            } else {
                CentraidIcon(iconKey = point.glyph?.icon.orEmpty(), tint = Surface.ink, size = 20.dp)
            }
        }
        Column(Modifier.weight(1f)) {
            Text(point.title, style = kitTextStyle(KitType.Key), color = Surface.ink)
            Text(
                point.body,
                style = kitTextStyle(KitType.Meta),
                color = Surface.meta,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
    }
}
