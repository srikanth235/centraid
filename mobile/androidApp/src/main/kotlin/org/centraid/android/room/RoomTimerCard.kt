package org.centraid.android.room

import android.icu.text.MeasureFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomTimer
import java.util.Locale
import kotlinx.coroutines.delay
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.rememberLargestText

private const val SECOND_MS = 1_000L

internal fun secondsLeft(endsAtMs: Long, nowMs: Long): Int =
    ((endsAtMs - nowMs + SECOND_MS - 1) / SECOND_MS).coerceAtLeast(0).toInt()

internal fun timeLeft(seconds: Int): String = "%d:%02d".format(Locale.ENGLISH, seconds / 60, seconds % 60)

internal fun timeLeftSaid(words: String, seconds: Int): String {
    val parts = listOf(seconds / 60 to MeasureUnit.MINUTE, seconds % 60 to MeasureUnit.SECOND)
        .filter { it.first > 0 }
        .map { Measure(it.first, it.second) }
        .ifEmpty { listOf(Measure(0, MeasureUnit.SECOND)) }
    val form = MeasureFormat.getInstance(Locale.ENGLISH, MeasureFormat.FormatWidth.WIDE)
    return words.replace("{time}", form.formatMeasures(*parts.toTypedArray()))
}

@Composable
internal fun RoomTimerCard(
    timer: RoomTimer,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    now: () -> Long = System::currentTimeMillis,
) {
    var left by remember(timer.ends_at_ms) { mutableIntStateOf(secondsLeft(timer.ends_at_ms, now())) }
    val tap by rememberUpdatedState(onTap)
    LaunchedEffect(timer.ends_at_ms) {
        while (true) {
            val remaining = timer.ends_at_ms - now()
            left = secondsLeft(timer.ends_at_ms, now())
            if (remaining <= 0) break
            delay((remaining - 1) % SECOND_MS + 1)
        }
        tap(timer.ended_selector_id)
    }
    val shape = RoundedCornerShape(28.dp)
    Column(
        modifier
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .fillMaxWidth()
            .shadow(8.dp, shape)
            .clip(shape)
            .background(Surface.card)
            .border(KitGeometry.HAIRLINE, Surface.border, shape)
            .testTag("room-timer"),
    ) {
        val share = (left.toFloat() / timer.total_seconds.coerceAtLeast(1)).coerceIn(0f, 1f)
        Box(Modifier.fillMaxWidth(share).height(4.dp).background(appAccent().fill))
        val inner = Modifier.fillMaxWidth().padding(start = 18.dp, end = 8.dp, top = 6.dp, bottom = 6.dp)
        if (rememberLargestText()) {
            Column(inner, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                TimeLeft(timer, left)
                TimerKeys(timer, onTap)
            }
        } else {
            Row(inner, verticalAlignment = Alignment.CenterVertically) {
                TimeLeft(timer, left, Modifier.weight(1f))
                TimerKeys(timer, onTap)
            }
        }
    }
}

@Composable
private fun TimeLeft(timer: RoomTimer, left: Int, modifier: Modifier = Modifier) {
    val said = timeLeftSaid(timer.left_a11y, left)
    Column(modifier.testTag("room-timer-left").clearAndSetSemantics { contentDescription = said }) {
        KitText(timer.label, KitType.Meta, Surface.meta)
        Text(
            timeLeft(left),
            style = kitTextStyle(KitType.Title).copy(fontSize = 24.sp, fontWeight = FontWeight.SemiBold, fontFeatureSettings = "tnum"),
            color = Surface.ink,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@Composable
private fun TimerKeys(timer: RoomTimer, onTap: (String) -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        timer.keys.forEach { key ->
            val press = rememberInsetPress()
            Box(
                Modifier
                    .then(press.button { onTap(key.selector_id) })
                    .testTag(key.selector_id)
                    .semantics { contentDescription = key.a11y_label }
                    .padding(vertical = 2.dp)
                    .widthIn(min = 52.dp)
                    .heightIn(min = 44.dp)
                    .then(press.face(CircleShape))
                    .background(Surface.fill, CircleShape)
                    .padding(horizontal = 10.dp),
                contentAlignment = Alignment.Center,
            ) { KitText(key.label, KitType.Key, Surface.ink, Modifier.clearAndSetSemantics { }, maxLines = 1) }
        }
    }
}
