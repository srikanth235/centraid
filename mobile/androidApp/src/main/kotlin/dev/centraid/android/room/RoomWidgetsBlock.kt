package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.dimensionResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomWidget
import centraid.core.v1.RoomWidgetSize
import centraid.core.v1.RoomWidgetState
import centraid.core.v1.RoomWidgets
import dev.centraid.android.R
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.ContentImage
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.android.kit.tokenSp
import dev.centraid.android.theme.LocalCentraidTokens
import dev.centraid.android.theme.centraidType
import dev.centraid.design.CentraidGeometry

private const val COLUMNS = CentraidGeometry.WIDGET_COLUMNS
private val GAP = CentraidGeometry.WIDGET_ANDROID_GAP.dp
private val INSET = CentraidGeometry.WIDGET_ANDROID_INSET.dp
private val ROW = CentraidGeometry.WIDGET_ANDROID_ROW_FLOOR.dp
private val PAD = CentraidGeometry.WIDGET_PAD.dp
private val PAD_WIDE = 16.dp
private val PAD_GLANCE = 4.dp
private val TRACKING = 0.5.sp
private val MOSAIC_GAP = CentraidGeometry.WIDGET_ANDROID_MOSAIC_GAP.dp

private fun floorOf(rows: Int): Dp = ROW * rows + GAP * (rows - 1).coerceAtLeast(0)

private fun spanOf(widget: RoomWidget): Int = when (widget.size) {
    RoomWidgetSize.ROOM_WIDGET_SIZE_SMALL -> 1
    RoomWidgetSize.ROOM_WIDGET_SIZE_MEDIUM -> 2
    else -> COLUMNS
}

private fun rowsOf(widget: RoomWidget): Int = if (widget.tall) 2 else 1

private fun isGlance(widget: RoomWidget) = widget.size == RoomWidgetSize.ROOM_WIDGET_SIZE_SMALL

private fun glanceText(widget: RoomWidget): Pair<String, String> {
    val glance = widget.glance
    return if (widget.state == RoomWidgetState.ROOM_WIDGET_STATE_CONTENT && glance != null) {
        glance.figure to glance.caption
    } else {
        "" to widget.invite
    }
}

@Composable
private fun WidgetRow(spans: List<Int>, minimumWidths: List<Int>, floor: Dp, content: @Composable () -> Unit) {
    Layout(content = content, modifier = Modifier.fillMaxWidth()) { measurables, constraints ->
        val gap = GAP.roundToPx()
        val total = constraints.maxWidth
        val unit = (total - gap * (COLUMNS - 1)) / COLUMNS
        fun widthOf(span: Int) = unit * span + gap * (span - 1)
        val needed = spans.mapIndexed { i, span ->
            maxOf(span, (minimumWidths[i] + gap + unit + gap - 1) / (unit + gap)).coerceAtMost(COLUMNS)
        }
        val widestGlance = needed.filterIndexed { i, _ -> spans[i] == 1 }.maxOrNull() ?: 1
        val glanceSpan = if (widestGlance > 2) COLUMNS else widestGlance
        val fitting = needed.mapIndexed { i, span -> if (spans[i] == 1) glanceSpan else span }
        val rows = mutableListOf(mutableListOf<Int>())
        var used = 0
        fitting.forEachIndexed { i, span ->
            if (used + span > COLUMNS) {
                rows.add(mutableListOf())
                used = 0
            }
            rows.last().add(i)
            used += span
        }
        val heights = rows.map { row ->
            maxOf(floor.roundToPx(), row.maxOf { measurables[it].minIntrinsicHeight(widthOf(fitting[it])) })
        }
        val rowOf = rows.flatMapIndexed { row, children -> children.map { it to row } }.toMap()
        val placeables = measurables.mapIndexed { i, m ->
            val tall = heights[rowOf.getValue(i)]
            m.measure(
                Constraints(
                    minWidth = widthOf(fitting[i]),
                    maxWidth = widthOf(fitting[i]),
                    minHeight = tall,
                    maxHeight = tall,
                ),
            )
        }
        layout(total, heights.sum() + gap * (rows.size - 1)) {
            var y = 0
            rows.forEachIndexed { row, children ->
                var x = 0
                children.forEach { i ->
                    placeables[i].place(x, y)
                    x += widthOf(fitting[i]) + gap
                }
                y += heights[row] + gap
            }
        }
    }
}

@Composable
internal fun RoomWidgetsBlock(
    widgets: RoomWidgets,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val byKey = widgets.widgets.associateBy { it.widget_key }
    val largest = rememberLargestText()
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val minimumFigure = centraidType("annotLabel").copy(fontSize = tokenSp(R.dimen.centraid_text_badge), fontWeight = FontWeight.SemiBold)
    val captionStyle = centraidType("eyebrow").copy(fontWeight = FontWeight.SemiBold)
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = INSET)
            .testTag("block-widgets"),
        verticalArrangement = Arrangement.spacedBy(GAP),
    ) {
        val rows = widgets.rows.map { row -> row.widget_keys.mapNotNull { byKey[it] } }.filter { it.isNotEmpty() }
        for (cards in if (largest) rows.flatten().map { listOf(it) } else rows) {
            WidgetRow(
                spans = cards.map { if (largest) COLUMNS else spanOf(it) },
                minimumWidths = cards.map { widget ->
                    if (!isGlance(widget)) 0 else {
                        val (figure, caption) = glanceText(widget)
                        val figureWidth = measurer.measure(figure, minimumFigure, softWrap = false, maxLines = 1).size.width
                        val wordWidth = caption.split(Regex("\\s+")).maxOfOrNull {
                            measurer.measure(it, captionStyle, softWrap = false, maxLines = 1).size.width
                        } ?: 0
                        maxOf(figureWidth, wordWidth) + with(density) { (PAD_GLANCE * 2).roundToPx() }
                    }
                },
                floor = floorOf(cards.maxOf { rowsOf(it) }),
            ) {
                for (widget in cards) WidgetCard(widget, onTap)
            }
        }
    }
}

@Composable
private fun WidgetCard(widget: RoomWidget, onTap: (String) -> Unit) {
    val large = widget.tall || widget.size == RoomWidgetSize.ROOM_WIDGET_SIZE_LARGE
    val shape = RoundedCornerShape((if (large) CentraidGeometry.WIDGET_ANDROID_RADIUS_LARGE else CentraidGeometry.WIDGET_ANDROID_RADIUS_SMALL).dp)
    val content = widget.state == RoomWidgetState.ROOM_WIDGET_STATE_CONTENT
    Box(
        Modifier
            .clip(shape)
            .background(Surface.card)
            .clickable(enabled = widget.selector_id.isNotEmpty()) { onTap(widget.selector_id) }
            .testTag(widget.selector_id.ifEmpty { "tile/${widget.widget_key}" })
            .semantics { contentDescription = widget.a11y_label; role = Role.Button },
    ) {
        val mosaic = widget.mosaic
        if (content && mosaic != null) {
            MosaicFace(widget, mosaic)
        } else {
            WidgetBody(widget, if (isGlance(widget)) Modifier.padding(horizontal = PAD_GLANCE, vertical = 2.dp) else Modifier.padding(horizontal = PAD_WIDE, vertical = PAD))
        }
    }
}

@Composable
private fun WText(
    text: String,
    color: Color,
    modifier: Modifier = Modifier,
    strong: Boolean = false,
    type: String = "annotLabel",
    minLines: Int = 1,
    maxLines: Int = 1,
    align: TextAlign? = null,
    tracking: androidx.compose.ui.unit.TextUnit = androidx.compose.ui.unit.TextUnit.Unspecified,
) {
    Text(
        text,
        color = color,
        style = centraidType(type),
        fontWeight = if (strong) FontWeight.SemiBold else FontWeight.Normal,
        letterSpacing = tracking,
        minLines = minLines,
        maxLines = maxLines,
        overflow = TextOverflow.Ellipsis,
        textAlign = align,
        modifier = modifier,
    )
}

@Composable
private fun WidgetBody(widget: RoomWidget, modifier: Modifier) {
    when (widget.state) {
        RoomWidgetState.ROOM_WIDGET_STATE_CONTENT -> when {
            widget.day != null -> DayFace(widget, widget.day!!, modifier)
            widget.checklist != null -> ChecklistFace(widget, widget.checklist!!, modifier)
            widget.glance != null -> GlanceFace(widget, widget.glance!!.figure, widget.glance!!.caption, modifier)
            widget.line != null -> LineFace(widget, widget.line!!.title, widget.line!!.meta, modifier)
        }
        RoomWidgetState.ROOM_WIDGET_STATE_EMPTY, RoomWidgetState.ROOM_WIDGET_STATE_UNKNOWN ->
            if (isGlance(widget)) {
                GlanceFace(widget, "", widget.invite, modifier, invites = widget.state == RoomWidgetState.ROOM_WIDGET_STATE_EMPTY && !widget.holds)
            } else {
                InvitationFace(widget, modifier)
            }
        else -> Unit
    }
}

@Composable
private fun DayFace(widget: RoomWidget, day: centraid.core.v1.RoomWidgetDay, modifier: Modifier) {
    val accent = appAccent(widget.app_key)
    val lines = if (rememberLargestText()) 4 else 1
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        WText(day.weekday.uppercase(), accent.text, strong = true, type = "eyebrow", tracking = TRACKING)
        Text(
            day.day_of_month,
            color = Surface.ink,
            fontSize = tokenSp(R.dimen.centraid_text_section),
            fontWeight = FontWeight.SemiBold,
        )
        day.events.forEach { event ->
            val chip = resolveCanvasHueColor(event.hue_key, accent.fill)
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(chip.copy(alpha = 0.16f))
                    .padding(horizontal = 10.dp, vertical = 4.dp),
            ) {
                WText(event.title, Surface.ink, strong = true, maxLines = lines)
                WText(event.span, Surface.body, maxLines = lines)
            }
        }
        Spacer(Modifier.weight(1f))
        WText(day.foot, Surface.meta)
    }
}

@Composable
private fun ChecklistFace(widget: RoomWidget, list: centraid.core.v1.RoomWidgetChecklist, modifier: Modifier) {
    val accent = appAccent(widget.app_key)
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            WText(widget.name, accent.text, strong = true, modifier = Modifier.weight(1f))
            if (widget.count_label.isNotEmpty()) {
                Box(
                    Modifier
                        .widthIn(min = 28.dp)
                        .heightIn(min = 28.dp)
                        .clip(CircleShape)
                        .background(accent.fill)
                        .padding(horizontal = 6.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        widget.count_label,
                        color = Color.White,
                        style = centraidType("annotLabel"),
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
        }
        list.titles.forEach { title ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.size(14.dp).border(2.dp, Surface.border, CircleShape))
                WText(title, Surface.ink, maxLines = if (rememberLargestText()) 4 else 1)
            }
        }
        Spacer(Modifier.weight(1f))
        WText(list.caption, Surface.meta)
    }
}

@Composable
private fun GlanceFace(widget: RoomWidget, figure: String, caption: String, modifier: Modifier, invites: Boolean = false) {
    val lead = rememberLargestText()
    val textAlign = if (lead) TextAlign.Start else TextAlign.Center
    val accent = appAccent(widget.app_key)
    val invitation = figure.isEmpty()
    Column(
        modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(2.dp, if (lead) Alignment.Top else Alignment.CenterVertically),
        horizontalAlignment = if (lead) Alignment.Start else Alignment.CenterHorizontally,
    ) {
        widget.glyph?.icon?.takeIf { it.isNotEmpty() }?.let {
            CentraidIcon(iconKey = it, tint = accent.text, size = 22.dp)
        }
        if (figure.isNotEmpty()) {
            BasicText(
                figure,
                style = centraidType("annotLabel").copy(color = Surface.ink, fontWeight = FontWeight.SemiBold, textAlign = textAlign),
                maxLines = 1,
                softWrap = false,
                autoSize = TextAutoSize.StepBased(
                    minFontSize = tokenSp(R.dimen.centraid_text_badge),
                    maxFontSize = tokenSp(R.dimen.centraid_text_meta),
                ),
            )
        }
        if (invitation && caption.isNotEmpty()) {
            val style = centraidType("eyebrow")
            BasicText(
                caption,
                style = style.copy(
                    color = if (invites) accent.text else Surface.meta,
                    fontWeight = if (invites) FontWeight.SemiBold else FontWeight.Normal,
                    textAlign = textAlign,
                    lineHeight = style.fontSize * 1.15f,
                ),
                maxLines = if (lead) 4 else 2,
                overflow = TextOverflow.Ellipsis,
                autoSize = TextAutoSize.StepBased(
                    minFontSize = style.fontSize * 0.9f,
                    maxFontSize = style.fontSize * 1.1f,
                ),
            )
        } else {
            WText(
                caption,
                Surface.meta,
                type = "eyebrow",
                minLines = 2,
                maxLines = 2,
                align = textAlign,
            )
        }
        if (widget.name.isNotEmpty() && !caption.equals(widget.name, ignoreCase = true)) {
            WText(widget.name, Surface.meta, type = "eyebrow", maxLines = 1, align = textAlign)
        }
    }
}

@Composable
private fun LineFace(widget: RoomWidget, title: String, line: String, modifier: Modifier) {
    val largest = rememberLargestText()
    val titleLines = if (largest) 2 else 1
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        WText(widget.name, appAccent(widget.app_key).text, strong = true)
        WText(title, Surface.ink, maxLines = titleLines)
        if (line.isNotEmpty() && !largest) WText(line, Surface.meta)
    }
}

@Composable
private fun InvitationFace(widget: RoomWidget, modifier: Modifier) {
    val accent = appAccent(widget.app_key).text
    val quiet = widget.holds || widget.state == RoomWidgetState.ROOM_WIDGET_STATE_UNKNOWN
    val inviteColor = if (quiet) Surface.body else accent
    val day = widget.day
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        when {
            day != null -> {
                WText(day.weekday.uppercase(), accent, strong = true, type = "eyebrow", tracking = TRACKING)
                Text(
                    day.day_of_month,
                    color = Surface.ink,
                    fontSize = tokenSp(R.dimen.centraid_text_section),
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(Modifier.weight(1f))
                WText(widget.invite, inviteColor, strong = !quiet, maxLines = 3)
                WText(widget.name, Surface.meta)
            }
            widget.mosaic != null || widget.widget_key == "photos" -> {
                WText(widget.name, accent, strong = true)
                Spacer(Modifier.weight(1f))
                WText(widget.invite, inviteColor, Modifier.fillMaxWidth(), strong = !quiet, maxLines = 3, align = TextAlign.Center)
                Spacer(Modifier.weight(1f))
            }
            else -> {
                WText(widget.name, accent, strong = true)
                Spacer(Modifier.weight(1f))
                WText(widget.invite, inviteColor, strong = !quiet, maxLines = 3)
            }
        }
    }
}

@Composable
private fun MosaicFace(widget: RoomWidget, mosaic: centraid.core.v1.RoomWidgetMosaic) {
    val thumbs = mosaic.thumbs
    val resolver = LocalRoomPhotoContentResolver.current
    val refs = remember(thumbs) { thumbs.map { it.ref }.filter(::shouldResolvePhotoReference) }
    var resolved by remember(resolver.scopeKey, refs) { mutableStateOf<Map<String, String>>(emptyMap()) }
    LaunchedEffect(resolver.scopeKey, refs) {
        if (resolver.scopeKey.isNotEmpty() && refs.isNotEmpty()) resolved = resolver.resolve(refs)
    }
    val tokens = LocalCentraidTokens.current

    @Composable
    fun cell(index: Int, modifier: Modifier) {
        Box(modifier.background(Surface.line)) {
            val ref = thumbs.getOrNull(index)?.ref.orEmpty()
            val path = ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolved[ref]
            if (!path.isNullOrEmpty()) ContentImage(path = path)
        }
    }
    Box(Modifier.fillMaxSize().heightIn(min = floorOf(2))) {
        Row(Modifier.matchParentSize(), horizontalArrangement = Arrangement.spacedBy(MOSAIC_GAP)) {
            cell(0, Modifier.weight(if (thumbs.size >= 3) 2f else 1f).fillMaxHeight())
            when (thumbs.size) {
                2 -> cell(1, Modifier.weight(1f).fillMaxHeight())
                3 -> Column(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(MOSAIC_GAP)) {
                    cell(1, Modifier.weight(1f).fillMaxWidth())
                    cell(2, Modifier.weight(1f).fillMaxWidth())
                }
                4 -> {
                    Column(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(MOSAIC_GAP)) {
                        cell(1, Modifier.weight(1f).fillMaxWidth())
                        cell(2, Modifier.weight(1f).fillMaxWidth())
                    }
                    cell(3, Modifier.weight(1f).fillMaxHeight())
                }
                in 5..Int.MAX_VALUE -> {
                    Column(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(MOSAIC_GAP)) {
                        cell(1, Modifier.weight(1f).fillMaxWidth())
                        cell(2, Modifier.weight(1f).fillMaxWidth())
                    }
                    Column(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(MOSAIC_GAP)) {
                        cell(3, Modifier.weight(1f).fillMaxWidth())
                        cell(4, Modifier.weight(1f).fillMaxWidth())
                    }
                }
            }
        }
        Column(
            Modifier.align(Alignment.BottomStart)
                .padding(PAD)
                .background(Surface.card, RoundedCornerShape(16.dp))
                .padding(horizontal = (tokens.spacing["3"] ?: 12).dp, vertical = (tokens.spacing["1"] ?: 4).dp),
        ) {
            WText(if (mosaic.caption.isEmpty()) widget.name else "${widget.name} · ${mosaic.caption}", Surface.ink, strong = true)
            if (mosaic.absent_line.isNotEmpty()) WText(mosaic.absent_line, Surface.meta)
        }
    }
}
