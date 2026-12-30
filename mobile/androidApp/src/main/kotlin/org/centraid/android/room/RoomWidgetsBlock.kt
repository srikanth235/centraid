package org.centraid.android.room

import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.textGrowth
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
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
import centraid.core.v1.RoomWidget
import centraid.core.v1.RoomWidgetSize
import centraid.core.v1.RoomWidgetState
import centraid.core.v1.RoomWidgets
import org.centraid.android.R
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.PhotoThumbnail
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.tokenSp
import org.centraid.android.kit.kitCard
import org.centraid.android.theme.LocalCentraidTokens
import org.centraid.android.theme.centraidType
import org.centraid.design.CentraidGeometry
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width

private const val COLUMNS = CentraidGeometry.WIDGET_COLUMNS
private const val SMALL_SPAN = COLUMNS / 3
private val GAP = CentraidGeometry.WIDGET_ANDROID_GAP.dp
private val INSET = KitGeometry.GUTTER
private val ROW = CentraidGeometry.WIDGET_ANDROID_ROW_FLOOR.dp
private val PAD = CentraidGeometry.WIDGET_PAD.dp
private val PAD_WIDE = 16.dp
private val PAD_GLANCE = 10.dp

private val MOSAIC_GAP = CentraidGeometry.WIDGET_ANDROID_MOSAIC_GAP.dp
private const val CHIP_TINT = 0.16f
private val CAPTION_INSET = 8.dp

private fun floorOf(rows: Int): Dp = ROW * rows + GAP * (rows - 1).coerceAtLeast(0)

private fun spanOf(widget: RoomWidget): Int = when (widget.size) {
    RoomWidgetSize.ROOM_WIDGET_SIZE_SMALL -> SMALL_SPAN
    RoomWidgetSize.ROOM_WIDGET_SIZE_MEDIUM -> COLUMNS / 2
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
        val widestGlance = needed.filterIndexed { i, _ -> spans[i] == SMALL_SPAN }.maxOrNull() ?: SMALL_SPAN
        val glanceSpan = if (widestGlance > COLUMNS / 2) COLUMNS else widestGlance
        val fitting = needed.mapIndexed { i, span -> if (spans[i] == SMALL_SPAN) glanceSpan else span }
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
        val stacked = rows.flatten().fold(mutableListOf<MutableList<RoomWidget>>()) { out, widget ->
            val last = out.lastOrNull()
            if (isGlance(widget) && last != null && last.size < 2 && isGlance(last[0])) last.add(widget) else out.add(mutableListOf(widget))
            out
        }
        for (cards in if (largest) stacked else rows) {
            WidgetRow(
                spans = cards.map { if (largest) (if (isGlance(it)) COLUMNS / 2 else COLUMNS) else spanOf(it) },
                minimumWidths = cards.map { widget ->
                    if (!isGlance(widget)) 0 else {
                        val (figure, caption) = glanceText(widget)
                        val figureWidth = measurer.measure(figure, minimumFigure, softWrap = false, maxLines = 1).size.width
                        val nameWidth = measurer.measure(widget.name, captionStyle, softWrap = false, maxLines = 1).size.width + with(density) { 22.dp.roundToPx() }
                        val wordWidth = caption.split(Regex("\\s+")).maxOfOrNull {
                            measurer.measure(it, captionStyle, softWrap = false, maxLines = 1).size.width
                        } ?: 0
                        maxOf(figureWidth, wordWidth, nameWidth) + with(density) { (PAD_GLANCE * 2).roundToPx() }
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
            .kitCard(shape)
            .clickable(enabled = widget.selector_id.isNotEmpty()) { onTap(widget.selector_id) }
            .testTag(widget.selector_id.ifEmpty { "tile/${widget.widget_key}" })
            .semantics { contentDescription = widget.a11y_label; role = Role.Button },
    ) {
        val mosaic = widget.mosaic
        if (content && mosaic != null) {
            MosaicFace(widget, mosaic)
        } else {
            WidgetBody(widget, onTap, if (isGlance(widget)) Modifier.padding(horizontal = PAD_GLANCE, vertical = PAD_GLANCE) else Modifier.padding(horizontal = PAD_WIDE, vertical = PAD))
        }
    }
}

@Composable
private fun WText(
    text: String,
    color: Color,
    modifier: Modifier = Modifier,
    strong: Boolean = false,
    medium: Boolean = false,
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
        fontWeight = if (strong) FontWeight.SemiBold else if (medium) FontWeight.Medium else FontWeight.Normal,
        letterSpacing = tracking,
        minLines = minLines,
        maxLines = maxLines,
        overflow = TextOverflow.Ellipsis,
        textAlign = align,
        modifier = modifier,
    )
}

@Composable
private fun WidgetBody(widget: RoomWidget, onTap: (String) -> Unit, modifier: Modifier) {
    when (widget.state) {
        RoomWidgetState.ROOM_WIDGET_STATE_CONTENT -> when {
            widget.day != null -> DayFace(widget, widget.day!!, modifier)
            widget.checklist != null -> ChecklistFace(widget, widget.checklist!!, modifier)
            widget.glance != null -> GlanceFace(widget, widget.glance!!.figure, widget.glance!!.caption, modifier)
            widget.line != null -> LineFace(widget, widget.line!!.title, widget.line!!.meta, modifier)
        }
        RoomWidgetState.ROOM_WIDGET_STATE_EMPTY, RoomWidgetState.ROOM_WIDGET_STATE_UNKNOWN ->
            if (isGlance(widget)) {
                GlanceFace(widget, "", widget.invite, modifier, invites = widget.state == RoomWidgetState.ROOM_WIDGET_STATE_EMPTY && !widget.holds, onTap = onTap)
            } else {
                InvitationFace(widget, onTap, modifier)
            }
        else -> Unit
    }
}

@Composable
private fun WidgetHeader(widget: RoomWidget, trailing: String = "") {
    val accent = appAccent(widget.app_key)
    val stacked = trailing.isNotEmpty() && textGrowth() > 1f
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        widget.glyph?.icon?.takeIf { it.isNotEmpty() }?.let {
            CentraidIcon(iconKey = it, tint = accent.text, size = 16.dp * textGrowth())
        }
        WText(widget.name, accent.text, strong = true, modifier = Modifier.weight(1f))
        if (trailing.isNotEmpty() && !stacked) WText(trailing, Surface.meta, strong = true)
    }
    if (stacked) WText(trailing, Surface.meta, strong = true, maxLines = Int.MAX_VALUE)
}

@Composable
private fun DayFace(widget: RoomWidget, day: centraid.core.v1.RoomWidgetDay, modifier: Modifier) {
    val accent = appAccent(widget.app_key)
    val lines = if (rememberLargestText()) 4 else 2
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        WidgetHeader(widget)
        if (day.nothing.isNotEmpty()) WText(day.nothing, Surface.body, maxLines = 2)
        day.events.forEach { event ->
            val chip = resolveCanvasHueColor(event.hue_key, accent.fill)
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(chip.copy(alpha = CHIP_TINT))
                    .padding(horizontal = 10.dp, vertical = 4.dp),
            ) {
                WText(event.title, Surface.ink, medium = true, maxLines = lines)
                WText(event.span, Surface.body, maxLines = lines)
            }
        }
        Spacer(Modifier.weight(1f))
        WText(day.foot, Surface.meta, maxLines = 2)
    }
}

@Composable
private fun ChecklistFace(widget: RoomWidget, list: centraid.core.v1.RoomWidgetChecklist, modifier: Modifier) {
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        WidgetHeader(widget, widget.count_label)
        val firstLine = with(LocalDensity.current) { centraidType("annotLabel").lineHeight.toDp() }
        list.titles.forEach { title ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.size(14.dp, firstLine), contentAlignment = Alignment.Center) {
                    Box(Modifier.size(14.dp).border(2.dp, Surface.meta, CircleShape))
                }
                WText(title, Surface.ink, maxLines = Int.MAX_VALUE)
            }
        }
    }
}

@Composable
private fun GlanceFace(widget: RoomWidget, figure: String, caption: String, modifier: Modifier, invites: Boolean = false, onTap: (String) -> Unit = {}) {
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        WidgetHeader(widget)
        if (figure.isNotEmpty()) {
            BasicText(
                figure,
                style = centraidType("title").copy(color = Surface.ink, fontWeight = FontWeight.SemiBold),
                maxLines = 1,
                softWrap = false,
            )
            if (caption.isNotEmpty()) WText(caption, Surface.meta, maxLines = 2)
        } else if (caption.isNotEmpty()) {
            WText(
                caption,
                if (invites) Surface.ink else Surface.body,
                strong = invites,
                maxLines = 4,
            )
        }
        Spacer(Modifier.weight(1f))
        SettingsKey(widget, onTap)
    }
}

@Composable
private fun SettingsKey(widget: RoomWidget, onTap: (String) -> Unit) {
    val settings = widget.settings ?: return
    Box(
        Modifier
            .heightIn(min = 32.dp)
            .clickable(role = Role.Button) { onTap(settings.selector_id) }
            .testTag(settings.selector_id),
        contentAlignment = Alignment.BottomStart,
    ) {
        WText(settings.label, appAccent("").text, strong = true, maxLines = Int.MAX_VALUE)
    }
}

@Composable
private fun LineFace(widget: RoomWidget, title: String, line: String, modifier: Modifier) {
    val largest = rememberLargestText()
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        WidgetHeader(widget)
        WText(title, Surface.ink, maxLines = 2)
        if (line.isNotEmpty()) WText(line, Surface.meta, maxLines = if (largest) 3 else 2)
    }
}

@Composable
private fun InvitationFace(widget: RoomWidget, onTap: (String) -> Unit, modifier: Modifier) {
    val quiet = widget.holds || widget.state == RoomWidgetState.ROOM_WIDGET_STATE_UNKNOWN
    val day = widget.day
    Column(modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        WidgetHeader(widget)
        WText(widget.invite, if (quiet) Surface.body else Surface.ink, strong = !quiet, maxLines = 3)
        if (day != null || widget.settings != null) Spacer(Modifier.weight(1f))
        if (day != null) WText(day.foot, Surface.meta, maxLines = 2)
        SettingsKey(widget, onTap)
    }
}

@Composable
private fun MosaicFace(widget: RoomWidget, mosaic: centraid.core.v1.RoomWidgetMosaic) {
    val thumbs = mosaic.thumbs
    val resolver = LocalRoomPhotoContentResolver.current
    val refs = remember(thumbs) { thumbs.map { it.ref }.filter(::shouldResolvePhotoReference) }
    val pictures = mosaic.pictures
    var resolved by remember(resolver.scopeKey, refs) { mutableStateOf<Map<String, String>>(emptyMap()) }
    LaunchedEffect(resolver.scopeKey, refs, pictures) {
        if (resolver.scopeKey.isNotEmpty() && refs.isNotEmpty()) resolved = resolver.resolve(refs)
    }
    val tokens = LocalCentraidTokens.current

    @Composable
    fun cell(index: Int, modifier: Modifier) {
        Box(modifier.background(Surface.line)) {
            val ref = thumbs.getOrNull(index)?.ref.orEmpty()
            val path = ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolved[ref]
            if (!path.isNullOrEmpty()) PhotoThumbnail(path)
        }
    }
    Box(Modifier.fillMaxSize().heightIn(min = floorOf(2))) {
        Row(Modifier.matchParentSize(), horizontalArrangement = Arrangement.spacedBy(MOSAIC_GAP)) {
            for (index in 0 until thumbs.size.coerceAtLeast(1)) cell(index, Modifier.weight(1f).fillMaxHeight())
        }
        Column(
            Modifier.align(Alignment.TopStart)
                .padding(CAPTION_INSET)
                .background(Surface.card, RoundedCornerShape(4.dp))
                .padding(horizontal = (tokens.spacing["2"] ?: 8).dp, vertical = 2.dp),
        ) {
            WText(if (mosaic.caption.isEmpty()) widget.name else "${widget.name} · ${mosaic.caption}", Surface.ink, strong = true)
            if (mosaic.absent_line.isNotEmpty()) WText(mosaic.absent_line, Surface.meta, maxLines = 2)
        }
    }
}
