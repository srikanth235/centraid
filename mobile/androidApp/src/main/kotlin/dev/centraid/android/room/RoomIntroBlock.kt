package dev.centraid.android.room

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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomIntro
import centraid.core.v1.RoomIntroPoint
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.CentraidMark
import dev.centraid.android.kit.CourtyardMarkView
import dev.centraid.android.kit.launchTarget
import dev.centraid.android.kit.kitBorderedCard
import dev.centraid.android.kit.InkButton
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.kitTextStyle

private val MARK_SIZE = 72.dp
private val POINT_GLYPH = 30.dp

/** A whole first page (`PartIntro`): mark, title, sentence, points in one card, and the pill with its quiet verb at the foot. */
@Composable
internal fun RoomIntroBlock(intro: RoomIntro, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier
            .fillMaxWidth()
            .padding(start = 24.dp, end = 24.dp, top = 40.dp, bottom = 24.dp)
            .testTag("block-intro"),
        horizontalAlignment = Alignment.Start,
    ) {
        Box(
            Modifier
                .launchTarget(hidden = true)
                .semantics { contentDescription = "Centraid" },
        ) {
            CentraidMark(size = MARK_SIZE)
        }
        Text(
            intro.title,
            style = kitTextStyle(KitType.Title),
            color = Surface.ink,
            modifier = Modifier
                .padding(top = 22.dp)
                .semantics { heading() },
        )
        if (intro.body.isNotEmpty()) {
            Text(
                intro.body,
                style = kitTextStyle(KitType.Row),
                color = Surface.body,
                modifier = Modifier.padding(top = 10.dp),
            )
        }
        Column(
            Modifier
                .fillMaxWidth()
                .padding(top = 30.dp)
                .kitBorderedCard(),
        ) {
            intro.points.forEachIndexed { at, point ->
                if (at > 0) RoomHairline(startIndent = POINT_INDENT)
                IntroPoint(point)
            }
        }
        Spacer(Modifier.height(32.dp))
        Spacer(Modifier.weight(1f))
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
                    .padding(top = 10.dp)
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .clickable { onTap(action.selector_id) }
                    .testTag(action.selector_id),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    action.label,
                    style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                    color = Surface.ink,
                )
            }
        }
    }
}

private val POINT_INDENT = 60.dp

@Composable
private fun IntroPoint(point: RoomIntroPoint) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 13.dp),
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
            Text(point.title, style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold), color = Surface.ink)
            Text(
                point.body,
                style = kitTextStyle(KitType.Meta),
                color = Surface.meta,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
    }
}
