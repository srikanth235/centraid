package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomDayMark
import centraid.core.v1.RoomMonth
import centraid.core.v1.RoomMonthDay
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationChevron
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.rememberLargestText

private const val WEEK = 7

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RoomMonthBlock(month: RoomMonth, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier
            .padding(horizontal = blockMargin())
            .fillMaxWidth()
            .kitCard()
            .padding(start = 8.dp, end = 8.dp, top = 4.dp, bottom = 12.dp)
            .testTag("block-month"),
    ) {
        // At the largest text a month's name needs the whole width, so its keys go under it.
        val largest = rememberLargestText()
        if (largest) MonthTitle(month.title, Modifier.fillMaxWidth())
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp),
            horizontalArrangement = Arrangement.End,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (!largest) MonthTitle(month.title, Modifier.weight(1f))
            month.earlier?.let { MonthStep(it, back = true, onTap) }
            month.later?.let { MonthStep(it, back = false, onTap) }
        }
        Row(Modifier.fillMaxWidth().clearAndSetSemantics { }) {
            month.weekdays.forEach { letter ->
                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) { FittedNumber(letter, Surface.meta) }
            }
        }
        val cells = List<RoomMonthDay?>(month.lead) { null } + month.days
        cells.chunked(WEEK).forEach { week ->
            Row(Modifier.fillMaxWidth()) {
                week.forEach { day ->
                    if (day == null) Spacer(Modifier.weight(1f)) else MonthDay(day, onTap, Modifier.weight(1f))
                }
                repeat(WEEK - week.size) { Spacer(Modifier.weight(1f)) }
            }
        }
        if (month.legend.isNotEmpty()) {
            FlowRow(
                Modifier.padding(start = 10.dp, end = 10.dp, top = 6.dp).clearAndSetSemantics { },
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                month.legend.forEach { key ->
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Box(Modifier.size(14.dp).then(dayMark(key.mark)))
                        KitText(key.label, KitType.Meta, Surface.meta)
                    }
                }
            }
        }
    }
}

@Composable
private fun MonthTitle(title: String, modifier: Modifier) =
    KitText(title, KitType.Section, Surface.ink, modifier.padding(start = 10.dp).semantics { heading() })

@Composable
private fun MonthStep(key: RoomAction, back: Boolean, onTap: (String) -> Unit) {
    val press = rememberInsetPress()
    Box(
        Modifier
            .size(48.dp)
            .then(press.button { onTap(key.selector_id) })
            .testTag(key.selector_id)
            .semantics { contentDescription = key.label },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(36.dp).then(press.face()), contentAlignment = Alignment.Center) {
            CentraidIcon(iconKey = LocalLayoutDirection.current.navigationChevron(back), tint = Surface.ink, size = 18.dp)
        }
    }
}

@Composable
private fun dayMark(mark: RoomDayMark): Modifier {
    val hue = appAccent().fill
    return when (mark) {
        RoomDayMark.ROOM_DAY_MARK_FILLED -> Modifier.background(hue, CircleShape)
        RoomDayMark.ROOM_DAY_MARK_DASHED -> Modifier.drawBehind {
            val line = 1.6.dp.toPx()
            drawCircle(
                hue,
                radius = (size.minDimension - line) / 2,
                center = Offset(size.width / 2, size.height / 2),
                style = Stroke(line, pathEffect = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 3.dp.toPx()))),
            )
        }
        else -> Modifier
    }
}

@Composable
private fun FittedNumber(text: String, color: Color, strong: Boolean = false) {
    val rung = if (strong) kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold) else kitTextStyle(KitType.Row)
    BasicText(
        text,
        style = rung.copy(color = color, fontFeatureSettings = "tnum", lineHeight = 1.2.em),
        maxLines = 1,
        softWrap = false,
        autoSize = TextAutoSize.StepBased(minFontSize = 8.sp, maxFontSize = rung.fontSize),
    )
}

@Composable
private fun MonthDay(day: RoomMonthDay, onTap: (String) -> Unit, modifier: Modifier) {
    val press = rememberInsetPress()
    val opens = day.selector_id.isNotEmpty()
    val shell = appAccent("")
    val plainToday = day.today && day.mark == RoomDayMark.ROOM_DAY_MARK_UNSPECIFIED
    val filled = plainToday || day.mark == RoomDayMark.ROOM_DAY_MARK_FILLED
    val ink = when {
        plainToday -> shell.onFill
        filled -> appAccent().onFill
        else -> Surface.ink
    }
    Box(
        modifier
            .height(48.dp)
            .then(if (opens) press.button { onTap(day.selector_id) }.testTag(day.selector_id) else Modifier)
            .semantics(mergeDescendants = true) { contentDescription = day.a11y_label },
        contentAlignment = Alignment.Center,
    ) {
        if (day.today && !plainToday) Box(Modifier.size(42.dp).border(2.dp, shell.fill, CircleShape))
        Box(
            Modifier
                .size(36.dp)
                .then(if (opens) press.face(filled = filled) else Modifier)
                .then(if (plainToday) Modifier.background(shell.fill, CircleShape) else dayMark(day.mark))
                .padding(4.dp)
                .clearAndSetSemantics { },
            contentAlignment = Alignment.Center,
        ) { FittedNumber(day.label, ink, day.today) }
    }
}
