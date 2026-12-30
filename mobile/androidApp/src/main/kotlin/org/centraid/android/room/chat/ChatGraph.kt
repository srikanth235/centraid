package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatGraph
import org.centraid.android.glance.DayBar
import org.centraid.android.glance.DayBars
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.HoldGridText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.filledClickable
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationChevron
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.rememberLargestText
import org.centraid.design.WidgetGround

@Composable
internal fun ChatGraphCard(graph: RoomChatGraph, onTap: (String) -> Unit) {
    val ground = WidgetGround.all[graph.ground] ?: return
    val largest = rememberLargestText()
    HoldGridText {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(Color(ground.ground)).padding(16.dp).testTag("chat-graph"),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Column(
                    Modifier.weight(1f).testTag("chat-graph-says").clearAndSetSemantics {
                        contentDescription = listOf(graph.figure, graph.caption, graph.a11y_label).filter(String::isNotEmpty).joinToString()
                    },
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    val figure = kitTextStyle(KitType.Title).copy(fontSize = 36.sp, lineHeight = 37.8.sp, letterSpacing = (-1).sp).asWritten()
                    Text(
                        graph.figure,
                        style = figure,
                        color = Color(ground.text),
                        maxLines = 1,
                        autoSize = TextAutoSize.StepBased(minFontSize = 16.sp, maxFontSize = figure.fontSize),
                    )
                    Text(
                        graph.caption,
                        style = kitTextStyle(KitType.Action).copy(fontWeight = FontWeight.Medium).asWritten(),
                        color = Color(ground.soft),
                    )
                }
                graph.earlier?.let { ChatGraphStep(it, ground, back = true, onTap) }
                graph.later?.let { ChatGraphStep(it, ground, back = false, onTap) }
            }
            ChatGraphBars(graph, largest)
            if (graph.spans.isNotEmpty()) ChatGraphSpans(graph.spans, ground, onTap)
        }
    }
}

@Composable
private fun ChatGraphBars(graph: RoomChatGraph, largest: Boolean) {
    val bars = remember(graph.bars) {
        graph.bars.map { DayBar(if (it.absent) null else it.height_milli / 1000f, it.label, it.bright) }
    }
    val wide = when {
        bars.size <= 5 -> 36.dp
        bars.size <= 7 -> 26.dp
        bars.size <= 12 -> 17.dp
        else -> 7.dp
    }
    val tall = if (largest) 72.dp else 124.dp
    DayBars(
        bars = bars,
        ground = graph.ground,
        height = if (bars.any { it.label.isNotEmpty() }) tall + 18.dp else tall,
        modifier = Modifier.padding(horizontal = if (largest && bars.size > 12) 6.dp else 0.dp).testTag("chat-graph-bars"),
        width = wide,
        average = graph.average_milli.takeIf { it > 0 }?.let { it / 1000f },
    )
}

@Composable
private fun ChatGraphStep(step: RoomAction, ground: WidgetGround, back: Boolean, onTap: (String) -> Unit) {
    Box(
        Modifier
            .size(CHAT_TARGET)
            .alpha(if (step.enabled) 1f else 0.45f)
            .clip(CircleShape)
            .background(Color(ground.panel))
            .filledClickable(step.enabled, role = Role.Button) { onTap(step.selector_id) }
            .testTag(step.selector_id.ifEmpty { if (back) "chat-graph-earlier" else "chat-graph-later" })
            .semantics { contentDescription = step.label },
        contentAlignment = Alignment.Center,
    ) { CentraidIcon(LocalLayoutDirection.current.navigationChevron(back), tint = Color(ground.text), size = 18.dp) }
}

@Composable
private fun ChatGraphSpans(spans: List<RoomAction>, ground: WidgetGround, onTap: (String) -> Unit) {
    Row(Modifier.fillMaxWidth().background(Color(ground.panel), CircleShape).padding(4.dp)) {
        spans.forEach { span ->
            val press = rememberInsetPress()
            Box(
                Modifier
                    .weight(1f)
                    .slimTarget(36.dp)
                    .then(press.radio(span.primary) { onTap(span.selector_id) })
                    .testTag(span.selector_id),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 36.dp)
                        .then(press.face(filled = true))
                        .then(if (span.primary) Modifier.background(Color(ground.text)) else Modifier),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        span.label,
                        style = kitTextStyle(KitType.Action),
                        color = Color(if (span.primary) ground.ground else ground.text),
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
