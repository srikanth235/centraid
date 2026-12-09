package dev.centraid.android.room

import dev.centraid.android.kit.kitCard
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomIntro
import centraid.core.v1.RoomIntroPoint
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.CentraidMark
import dev.centraid.android.kit.InkButton
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.kitTextStyle

private val MARK_SIZE = 104.dp

/** A whole first page (`PartIntro`): mark, title, sentence, points, and the pill with its quiet verb at the foot. */
@Composable
internal fun RoomIntroBlock(intro: RoomIntro, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier
            .fillMaxWidth()
            .padding(start = if (intro.carded) 16.dp else 32.dp, end = if (intro.carded) 16.dp else 32.dp, top = 40.dp, bottom = 24.dp)
            .testTag("block-intro"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
      Column(
        Modifier.fillMaxWidth().then(if (intro.carded) Modifier.kitCard().padding(20.dp) else Modifier),
        horizontalAlignment = Alignment.CenterHorizontally,
      ) {
        val markShape = RoundedCornerShape(MARK_SIZE * 27f / 120f)
        Box(
            Modifier
                .size(MARK_SIZE)
                .background(Surface.card, markShape)
                .border(1.5.dp, Surface.border, markShape)
                .semantics { contentDescription = "Centraid" },
            contentAlignment = Alignment.Center,
        ) {
            CentraidMark(size = MARK_SIZE * 92f / 120f)
        }
        Text(
            intro.title,
            style = kitTextStyle(KitType.Title),
            color = Surface.ink,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .padding(top = 28.dp, bottom = 8.dp)
                .semantics { heading() },
        )
        if (intro.body.isNotEmpty()) {
            Text(intro.body, style = kitTextStyle(KitType.Row), color = Surface.meta, textAlign = TextAlign.Center)
        }
      }
        if (intro.carded && intro.points_heading.isNotEmpty()) {
            Text(
                intro.points_heading,
                style = kitTextStyle(KitType.Meta),
                color = Surface.meta,
                modifier = Modifier.fillMaxWidth().padding(top = 24.dp, bottom = 6.dp, start = 4.dp),
            )
        }
        Column(
            Modifier
                .fillMaxWidth()
                .padding(top = if (intro.carded) 0.dp else 36.dp)
                .then(if (intro.carded) Modifier.kitCard().padding(16.dp) else Modifier),
            verticalArrangement = Arrangement.spacedBy(22.dp),
        ) {
            intro.points.forEach { IntroPoint(it) }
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

@Composable
private fun IntroPoint(point: RoomIntroPoint) {
    Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.Top) {
        Box(
            Modifier
                .size(40.dp)
                .background(Surface.fill, RoundedCornerShape(12.dp)),
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(iconKey = point.glyph?.icon.orEmpty(), tint = Surface.ink, size = 20.dp)
        }
        Column(Modifier.weight(1f)) {
            Text(point.title, style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold), color = Surface.ink)
            Text(
                point.body,
                style = kitTextStyle(KitType.Row),
                color = Surface.meta,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
    }
}
