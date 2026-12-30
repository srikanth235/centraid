package org.centraid.android.room.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChatReply
import centraid.core.v1.RoomChatSource
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomRichSpan
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.grown
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationChevron
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.room.RoomMarkView
import org.centraid.android.room.eachPiece
import org.centraid.design.CentraidCatalog

@Composable
internal fun ChatLead(reply: RoomChatReply, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val spans = reply.lead?.spans.orEmpty()
    val face = reply.face
    if (face == null) return ChatSentence(spans, onTap, modifier.fillMaxWidth())
    val mark: @Composable () -> Unit = { RoomMarkView(RoomMark(initials = face), onTap, size = 56.dp) }
    if (rememberLargestText()) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            mark()
            ChatSentence(spans, onTap, modifier)
        }
    } else {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            mark()
            ChatSentence(spans, onTap, modifier.weight(1f))
        }
    }
}

@Composable
private fun ChatSentence(spans: List<RoomRichSpan>, onTap: (String) -> Unit, modifier: Modifier) {
    val rules = mutableListOf<Triple<Int, Int, Color>>()
    val strong = SpanStyle(fontWeight = FontWeight.SemiBold)
    val words = AnnotatedString.Builder().apply {
        spans.forEach { span ->
            val from = length
            when {
                span.selector_id.isNotEmpty() -> {
                    withLink(LinkAnnotation.Clickable(span.selector_id, TextLinkStyles(strong)) { onTap(span.selector_id) }) { append(span.text) }
                    rules += Triple(from, length, appAccent(span.hue_key).text)
                }
                span.bold -> withStyle(strong) { append(span.text) }
                else -> append(span.text)
            }
        }
    }.toAnnotatedString()
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    Text(
        words,
        style = kitTextStyle(KitType.Section).copy(lineHeight = 27.sp, fontWeight = FontWeight.Medium, letterSpacing = (-0.1).sp).asWritten(),
        color = Surface.ink,
        onTextLayout = { layout = it },
        modifier = modifier.testTag("chat-lead").drawBehind {
            val drawn = layout ?: return@drawBehind
            rules.forEach { (from, until, color) ->
                drawn.eachPiece(from, until) { line, box ->
                    val y = drawn.getLineBaseline(line) + 5.dp.toPx()
                    drawLine(color, Offset(box.left, y), Offset(box.right, y), 2.dp.toPx())
                }
            }
        },
    )
}

@Composable
internal fun ChatSource(source: RoomChatSource, onTap: (String) -> Unit) {
    val style = kitTextStyle(KitType.Subtitle).copy(lineHeight = 20.sp).asWritten()
    if (source.selector_id.isEmpty()) {
        Text(source.text, style = style, color = Surface.meta, modifier = Modifier.testTag("chat-source"))
        return
    }
    Row(
        Modifier
            .slimTarget(32.dp)
            .clip(RoundedCornerShape(8.dp))
            .clickable(role = Role.Button) { onTap(source.selector_id) }
            .testTag(source.selector_id)
            .padding(vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CentraidCatalog.byId[source.app_key]?.let { CentraidIcon(it.iconKey.removeSuffix("Filled"), tint = appAccent(source.app_key).text, size = 16.dp.grown()) }
        Text(source.text, style = style, color = Surface.body, modifier = Modifier.weight(1f, fill = false))
        CentraidIcon(LocalLayoutDirection.current.navigationChevron(back = false), tint = Surface.meta, size = 13.dp.grown())
    }
}

@Composable
internal fun ChatNote(note: String) {
    Row(Modifier.fillMaxWidth().testTag("chat-note"), horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.Top) {
        CentraidIcon("Sparkle", tint = Surface.meta, size = 16.dp.grown(), modifier = Modifier.padding(top = 2.dp))
        ChatText(note, KitType.Subtitle, Surface.meta, Modifier.weight(1f))
    }
}
