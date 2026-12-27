package org.centraid.android.room

import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomHealthMetric
import centraid.core.v1.RoomHealthMetrics
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberLargestText

/** Health's metric cards (`PartHealthMetrics`): wide cards, then small tiles two to a row. */
@Composable
internal fun RoomHealthMetricsBlock(metrics: RoomHealthMetrics, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val columns = if (rememberLargestText()) 1 else 2
    Column(
        modifier
            .fillMaxWidth()
            .padding(
                horizontal = when {
                    LocalBlockInSection.current -> 0.dp
                    LocalBlockInCard.current -> 8.dp
                    else -> KitGeometry.GUTTER
                },
                vertical = 4.dp,
            )
            .testTag("block-health-metrics"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        metrics.metrics.filter { it.wide }.forEach { HealthMetricCard(it, onTap, Modifier.fillMaxWidth()) }
        metrics.metrics.filter { !it.wide }.chunked(columns).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { HealthMetricCard(it, onTap, Modifier.weight(1f)) }
                repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun HealthMetricCard(metric: RoomHealthMetric, onTap: (String) -> Unit, modifier: Modifier) {
    val accent = appAccent("health")
    Column(
        modifier
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .clickable(enabled = metric.selector_id.isNotEmpty()) { onTap(metric.selector_id) }
            .semantics { contentDescription = metric.a11y_label }
            .testTag(metric.selector_id.ifEmpty { "health-metric" })
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (metric.icon.isNotEmpty()) CentraidIcon(iconKey = metric.icon, tint = accent.text, size = if (metric.wide) 16.dp else 14.dp)
            Text(
                metric.label,
                style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                color = if (metric.plain_label) Surface.meta else accent.text,
                maxLines = 1,
                modifier = Modifier.weight(1f),
            )
            if (metric.wide && metric.when_.isNotEmpty()) KitText(metric.when_, KitType.Meta, Surface.meta)
        }
        Row(verticalAlignment = Alignment.Bottom) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (metric.value_parts.isNotEmpty()) {
                        metric.value_parts.forEach { part ->
                            if (part.unit) {
                                KitText(part.text, KitType.Meta, Surface.meta, Modifier.alignByBaseline())
                            } else {
                                Text(
                                    part.text,
                                    modifier = Modifier.alignByBaseline(),
                                    style = kitTextStyle(KitType.Title).copy(fontSize = if (metric.wide) 28.sp else 22.sp),
                                    color = Surface.ink,
                                )
                            }
                        }
                    } else {
                        Text(
                            metric.value_,
                            modifier = Modifier.alignByBaseline(),
                            style = kitTextStyle(KitType.Title).copy(fontSize = if (metric.wide) 28.sp else 22.sp),
                            color = Surface.ink,
                        )
                    }
                    if (metric.unit.isNotEmpty()) KitText(metric.unit, KitType.Meta, Surface.meta, Modifier.alignByBaseline())
                }
                val line = if (metric.wide || metric.when_.isEmpty()) metric.typical else metric.when_
                if (line.isNotEmpty()) {
                    KitText(
                        line,
                        KitType.Meta,
                        if (metric.good) StateColor.Green.text else Surface.meta,
                        if (metric.good) {
                            Modifier
                                .background(StateColor.Green.text.copy(alpha = 0.12f), RoundedCornerShape(percent = 50))
                                .padding(horizontal = 8.dp, vertical = 2.dp)
                        } else {
                            Modifier
                        },
                    )
                }
            }
            if (metric.wide && metric.spark_bp.isNotEmpty()) {
                Row(
                    Modifier.height(40.dp).clearAndSetSemantics { },
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    metric.spark_bp.forEachIndexed { index, bp ->
                        val last = index == metric.spark_bp.lastIndex
                        val height = if (bp < 0) 3.dp else (40f * bp / 10_000f).coerceAtLeast(3f).dp
                        Box(
                            Modifier
                                .width(7.dp)
                                .height(height)
                                .background(if (last) accent.fill else Surface.border, RoundedCornerShape(2.dp)),
                        )
                    }
                }
            }
        }
        if (metric.note.isNotEmpty()) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                KitText(metric.note, KitType.Meta, Surface.meta, Modifier.weight(1f))
                metric.take?.let { take ->
                    Text(
                        take.label,
                        style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                        color = accent.text,
                        modifier = Modifier
                            .heightIn(min = 44.dp)
                            .clickable { onTap(take.selector_id) }
                            .testTag(take.selector_id)
                            .wrapContentHeight(Alignment.CenterVertically),
                    )
                }
            }
        }
    }
}
