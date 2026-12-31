package org.centraid.android.glance

import android.app.PendingIntent
import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.graphics.drawable.Icon
import android.os.Build
import android.os.SystemClock
import android.text.Layout
import android.text.StaticLayout
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.TextUtils
import android.util.DisplayMetrics
import android.util.SizeF
import android.util.TypedValue
import android.view.View
import android.widget.RemoteViews
import androidx.compose.ui.graphics.asAndroidPath
import androidx.core.content.res.ResourcesCompat
import centraid.core.v1.MemberWidgetButton
import centraid.core.v1.MemberWidgetCard
import centraid.core.v1.MemberWidgetDoseState
import centraid.core.v1.MemberWidgetDrawing
import centraid.core.v1.MemberWidgetPicture
import centraid.core.v1.MemberWidgetRow
import centraid.core.v1.MemberWidgetSize
import centraid.core.v1.MemberWidgetSky
import centraid.core.v1.MemberWidgetTone
import org.centraid.android.R
import org.centraid.android.kit.iconPaths
import org.centraid.design.KitWords
import org.centraid.design.WidgetGround
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

/** The colors one card is drawn in. The core sends the ground's name; the values are the design tokens. */
internal class WidgetPaint(
    val ground: Int, val panel: Int, val text: Int, val soft: Int, val accent: Int, val dim: Int, val bar: Int,
)

internal fun widgetPaint(
    context: Context, name: String, tone: MemberWidgetTone = MemberWidgetTone.MEMBER_WIDGET_TONE_COLOR, night: Boolean = false,
): WidgetPaint {
    val set = WidgetGround.all[name] ?: WidgetGround.all.getValue("blue")
    fun color(id: Int) = context.getColor(id)
    if (tone == MemberWidgetTone.MEMBER_WIDGET_TONE_PHONE && Build.VERSION.SDK_INT >= 31) {
        return WidgetPaint(
            color(android.R.color.system_accent1_600), color(android.R.color.system_accent1_800),
            color(android.R.color.system_accent1_0), color(android.R.color.system_accent1_100),
            color(android.R.color.system_accent3_200), color(android.R.color.system_accent1_400),
            color(android.R.color.system_accent1_200),
        )
    }
    if (tone != MemberWidgetTone.MEMBER_WIDGET_TONE_QUIET) {
        return WidgetPaint(set.ground, set.panel, set.text, set.soft, set.accent, set.dim, set.bar)
    }
    val dim = if (night) set.quietDimDark else set.quietDim
    return WidgetPaint(
        color(R.color.centraid_surface_card), color(R.color.centraid_surface_fill), color(R.color.centraid_text_ink),
        color(R.color.centraid_text_body), if (night) set.quietDark else set.quiet, dim, dim,
    )
}

/** Every widget, on the Home Screen and inside Centraid. */
internal object MemberViews {
    /** What stands where no widget is chosen, where the chosen one was deleted, or where it cannot be read. */
    fun blank(size: MemberWidgetSize?, ask: String, title: String = KitWords.WIDGET_MEMBER): MemberWidgetCard {
        return MemberWidgetCard(
            size = size ?: MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL, drawing = MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_SAY,
            tone = MemberWidgetTone.MEMBER_WIDGET_TONE_QUIET, label = title, answer = ask,
            spoken = "$title. $ask",
        )
    }

    /** One picture for each size in dp the launcher reports, so none is stretched. [tap] is for a tile that says nothing yet. */
    fun draw(
        context: Context, card: MemberWidgetCard, images: Map<String, Bitmap>, owner: String, slot: Int,
        sizes: List<SizeF> = emptyList(), tap: PendingIntent? = null,
    ): RemoteViews {
        val known = card.size.value in 1..3 && card.drawing.value in 1..15 && card.rows.size <= 12 && card.percent in 0..100
        val shown = if (known) card else blank(card.size, KitWords.WIDGET_CHOOSE_ANOTHER)
        val each = sizes.ifEmpty { listOf(SizeF(if (shown.size.value == 1) 158f else 338f, if (shown.size.value == 3) 354f else 158f)) }
        val copies = if (turns(shown)) 2 else 1
        val sharp = sharpness(each, copies, context.resources.displayMetrics)
        fun one(size: SizeF) = MemberTile(context, shown, images, owner, slot, size, sharp, tap).views()
        return when {
            each.size == 1 -> one(each[0])
            Build.VERSION.SDK_INT >= 31 -> RemoteViews(each.associateWith(::one))
            else -> RemoteViews(one(each[1]), one(each[0]))
        }
    }

    /** Whether the tile follows the phone between light and dark, and so holds a picture for each. */
    fun turns(card: MemberWidgetCard) = card.tone == MemberWidgetTone.MEMBER_WIDGET_TONE_QUIET && Build.VERSION.SDK_INT >= 31

    /** Pixels of the pictures for each pixel of the screen: a launcher refuses pictures of more than a screen and a half in all. */
    fun sharpness(sizes: List<SizeF>, copies: Int, screen: DisplayMetrics): Float {
        val room = screen.widthPixels.toFloat() * screen.heightPixels * 1.4f / (screen.density * screen.density)
        return min(1f, sqrt(room / (copies * sizes.map { it.width * it.height }.sum())))
    }
}

private enum class Ink { Text, Soft, Button, White }

/**
 * One tile. Everything is placed on a 158 or 338 unit wide drawing that grows to the real tile: shapes go into one
 * picture with the words, because a launcher cannot use our font. Touch areas and a running clock stand over it as real views.
 */
private class MemberTile(
    private val context: Context, private val card: MemberWidgetCard, private val images: Map<String, Bitmap>,
    private val owner: String, private val slot: Int, size: SizeF, private val sharp: Float, private val tap: PendingIntent?,
) {
    private val wide = size.width
    private val high = size.height
    private val small = card.size.value == 1
    private val large = card.size.value == 3
    private val config = context.resources.configuration
    private val density = context.resources.displayMetrics.density
    private val rtl = config.layoutDirection == View.LAYOUT_DIRECTION_RTL
    private val scale = min(wide / (if (small) 158f else 338f), high / (if (large) 354f else 158f)).coerceIn(0.5f, 1.6f)
    private val u = scale * density
    private val w = wide / scale
    private val h = high / scale
    private val big = config.fontScale > 1.3f
    private val grown = if (big) 1.4f else config.fontScale.coerceIn(0.85f, 1.15f)
    /** A touch area of 48 dp, in this drawing's units. */
    private val finger = 48f / scale

    private val strong = face(R.font.instrument_sans_semibold, Typeface.DEFAULT_BOLD)
    private val plain = face(R.font.instrument_sans_book, Typeface.DEFAULT)
    /** The phone's own font at our weight, for a clock the phone ticks by itself. */
    private val clock = if (Build.VERSION.SDK_INT >= 28) Typeface.create(Typeface.SANS_SERIF, 600, false) else Typeface.DEFAULT_BOLD

    private val nightNow = config.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    private val turns = MemberViews.turns(card)
    private val paints = (if (turns) listOf(false, true) else listOf(nightNow)).map { night ->
        val mode = Configuration(config).apply {
            uiMode = (uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or
                (if (night) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO)
        }
        widgetPaint(context.createConfigurationContext(mode), card.ground, card.tone, night)
    }
    private val pictures = paints.map {
        fun pixels(side: Float) = (side * density * sharp).roundToInt().coerceAtLeast(1)
        Bitmap.createBitmap(pixels(wide), pixels(high), Bitmap.Config.ARGB_8888)
    }
    private val sheets = pictures.map { picture ->
        Canvas(picture).apply {
            if (rtl) scale(-1f, 1f, picture.width / 2f, 0f)
            scale(u * sharp, u * sharp)
        }
    }
    private val tile = RemoteViews(context.packageName, R.layout.member_tile)

    private fun face(id: Int, other: Typeface) = runCatching { ResourcesCompat.getFont(context, id) }.getOrNull() ?: other

    fun views(): RemoteViews {
        tile.removeAllViews(R.id.member_over)
        shape { color -> drawColor(color.ground) }
        tile.setContentDescription(android.R.id.background, card.spoken)
        if (tap != null) tile.setOnClickPendingIntent(android.R.id.background, tap)
        else if (card.open_token.isNotEmpty()) link(tile, android.R.id.background, card.open_token)
        if (big && card.drawing != MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PHOTO) largest() else picture()
        val round = if (Build.VERSION.SDK_INT >= 31) {
            context.resources.getDimension(android.R.dimen.system_app_widget_background_radius)
        } else {
            24f * density
        }
        pictures.forEach { clip(it, round * sharp) }
        if (turns) {
            tile.setIcon(R.id.member_picture, "setImageIcon", Icon.createWithBitmap(pictures[0]), Icon.createWithBitmap(pictures[1]))
        } else {
            tile.setImageViewBitmap(R.id.member_picture, pictures[0])
        }
        return RemoteViews(context.packageName, R.layout.member_frame).apply {
            removeAllViews(R.id.member_frame)
            addView(R.id.member_frame, tile)
        }
    }

    private fun clip(picture: Bitmap, round: Float) {
        val corners = Path().apply {
            addRoundRect(0f, 0f, picture.width.toFloat(), picture.height.toFloat(), round, round, Path.Direction.CW)
            fillType = Path.FillType.INVERSE_WINDING
        }
        val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.CLEAR) }
        Canvas(picture).drawPath(corners, edge)
    }

    private fun picture() {
        when (card.drawing) {
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_NEXT -> if (small) nextSmall() else nextWide()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_COUNT -> if (small || card.heading.isEmpty()) countSmall() else countWide()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_FACE -> birthday()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_LIST -> list()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_LEVEL -> level()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_DOSES -> medicines()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_RING -> ring()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_BARS -> if (small) sleep() else spending()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_TOUCH -> touch()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PHOTO -> photo()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PAPER -> note()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PAGE -> document()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_DAY -> day()
            MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_ROWS -> table()
            else -> say()
        }
    }

    // Shapes

    private val ink = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)

    private fun shape(draw: Canvas.(WidgetPaint) -> Unit) = sheets.forEachIndexed { index, sheet -> sheet.draw(paints[index]) }

    private fun fill(color: Int) = ink.apply {
        reset()
        isAntiAlias = true
        isFilterBitmap = true
        this.color = color
    }

    private fun line(color: Int, width: Float) = fill(color).apply {
        style = Paint.Style.STROKE
        strokeWidth = width
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    private fun panel(x: Float, y: Float, wide: Float, high: Float, round: Float, color: (WidgetPaint) -> Int = { it.panel }) =
        shape { drawRoundRect(x, y, x + wide, y + high, round, round, fill(color(it))) }

    private fun ring(cx: Float, cy: Float, size: Float, stroke: Float, color: (WidgetPaint) -> Int) =
        shape { drawCircle(cx, cy, (size - stroke) / 2, line(color(it), stroke)) }

    /** Runs [draw] about a point without the mirroring of a phone that reads right to left. */
    private fun Canvas.upright(cx: Float, cy: Float, draw: Canvas.() -> Unit) {
        save()
        translate(cx, cy)
        if (rtl) scale(-1f, 1f)
        draw()
        restore()
    }

    private fun icon(key: String, cx: Float, cy: Float, size: Float, stroke: Float = 1.8f, color: (WidgetPaint) -> Int) = shape { look ->
        upright(cx, cy) {
            scale(size / 24, size / 24)
            translate(-12f, -12f)
            for ((path, filled) in iconPaths(key)) {
                drawPath(path.asAndroidPath(), if (filled) fill(color(look)) else line(color(look), stroke))
            }
        }
    }

    private fun MemberWidgetPicture.image() = images[photo_id.ifEmpty { hash }]

    private fun crop(image: Bitmap, x: Float, y: Float, wide: Float, high: Float, top: Boolean = false, round: Float = 0f) = shape {
        val fit = max(wide / image.width, high / image.height)
        val across = image.width * fit
        val down = image.height * fit
        val hole = Path().apply { addRoundRect(x, y, x + wide, y + high, round, round, Path.Direction.CW) }
        save()
        clipPath(hole)
        upright(x + wide / 2, y) {
            val start = if (top) 0f else (high - down) / 2
            drawBitmap(image, null, RectF(-across / 2, start, across / 2, start + down), fill(-1))
        }
        restore()
    }

    private fun face(picture: MemberWidgetPicture, x: Float, y: Float, size: Float, on: (WidgetPaint) -> Int = { it.panel }) {
        val image = picture.image()
        if (image != null) {
            crop(image, x, y, size, size, round = size / 2)
            return
        }
        panel(x, y, size, size, size / 2, on)
        letters(picture.initials, x + size / 2, y + size / 2, size * 0.4f) { it.text }
    }

    private fun letters(text: String, cx: Float, cy: Float, size: Float, color: (WidgetPaint) -> Int) = shape { look ->
        upright(cx, cy) {
            val word = fill(color(look)).apply {
                typeface = strong
                textSize = size
                textAlign = Paint.Align.CENTER
            }
            drawText(text, 0f, -(word.ascent() + word.descent()) / 2, word)
        }
    }

    private fun dots(x: Float, bottom: Float, row: Int, size: Float, gap: Float) {
        val left = card.dots ?: return
        val lines = max(1, left.total / row)
        val top = bottom - lines * size - (lines - 1) * gap
        shape { look ->
            for (i in 0 until lines * row) {
                val lit = i >= left.total - left.lit
                val cx = x + (i % row) * (size + gap) + size / 2
                drawCircle(cx, top + (i / row) * (size + gap) + size / 2, size / 2, fill(if (lit) look.accent else look.dim))
            }
        }
    }

    private fun moon(cx: Float, cy: Float, radius: Float, stars: List<Triple<Float, Float, Float>>) = shape { look ->
        val whole = Path().apply { addCircle(cx, cy, radius, Path.Direction.CW) }
        val bite = Path().apply { addCircle(cx - radius * 0.47f, cy - radius * 0.3f, radius * 0.885f, Path.Direction.CW) }
        whole.op(bite, Path.Op.DIFFERENCE)
        drawPath(whole, fill(look.accent))
        for ((x, y, size) in stars) drawCircle(cx + x, cy + y, size, fill(look.soft))
    }

    // Words

    private class Fit(val lines: StaticLayout, val size: Float, val high: Float, val wide: Float)

    private fun fit(
        text: String, room: Float, size: Float, strong: Boolean = true, lines: Int = 1, least: Float = 0.7f,
        face: Typeface = if (strong) this.strong else plain,
    ): Fit {
        val brush = TextPaint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG).apply {
            typeface = face
            letterSpacing = if (!strong || size < 20) 0f else if (size < 28) -0.013f else -0.024f
        }
        val space = (room * u).roundToInt().coerceAtLeast(1)
        val along = TextDirectionHeuristics.FIRSTSTRONG_LTR.isRtl(text, 0, text.length) == rtl
        fun lay(most: Int) = StaticLayout.Builder.obtain(text, 0, text.length, brush, space).setIncludePad(false)
            .setTextDirection(TextDirectionHeuristics.FIRSTSTRONG_LTR)
            .setAlignment(if (along) Layout.Alignment.ALIGN_NORMAL else Layout.Alignment.ALIGN_OPPOSITE)
            .setMaxLines(most).setEllipsize(TextUtils.TruncateAt.END).build()
        val parts = text.split(' ')
        var points = size * grown
        val smallest = points * least
        while (true) {
            brush.textSize = points * u
            val whole = lay(Int.MAX_VALUE)
            val fits = whole.lineCount <= lines && parts.all { brush.measureText(it) <= space }
            if (fits || points <= smallest) {
                val shown = if (whole.lineCount <= lines) whole else lay(lines)
                val wide = (0 until shown.lineCount).maxOfOrNull { shown.getLineWidth(it) } ?: 0f
                return Fit(shown, points, shown.height / u, min(room, wide / u))
            }
            points = max(smallest, points - 0.5f)
        }
    }

    private fun Ink.color(look: WidgetPaint) = when (this) {
        Ink.Text -> look.text
        Ink.Soft -> look.soft
        Ink.Button -> look.ground
        Ink.White -> 0xFFFFFFFF.toInt()
    }

    private fun RemoteViews.paint(view: Int, color: Ink) {
        if (turns) setColorInt(view, "setTextColor", color.color(paints[0]), color.color(paints[1]))
        else setTextColor(view, color.color(paints[0]))
    }

    private fun RemoteViews.at(x: Float, y: Float, wide: Float, below: Float = 0f) {
        val start = (x * u).roundToInt()
        val end = ((w - x - wide) * u).roundToInt()
        setViewPadding(R.id.member_spot, if (rtl) end else start, (y * u).roundToInt(), if (rtl) start else end, (below * u).roundToInt())
    }

    /** Draws words from [x], or towards the left from it on a phone that reads right to left. */
    private fun put(fit: Fit, x: Float, y: Float, color: Ink = Ink.Text): Float {
        shape { look ->
            fit.lines.paint.color = color.color(look)
            upright(x, y) {
                scale(1 / u, 1 / u)
                if (rtl) translate(-fit.lines.width.toFloat(), 0f)
                fit.lines.draw(this)
            }
        }
        return y + fit.high
    }

    private fun words(
        text: String, x: Float, y: Float, room: Float, size: Float, color: Ink = Ink.Text, strong: Boolean = true, lines: Int = 1,
    ): Float = if (text.isEmpty()) y else put(fit(text, room, size, strong, lines), x, y, color)

    /** Words that end at [bottom]; answers where they start. */
    private fun above(
        text: String, x: Float, bottom: Float, room: Float, size: Float, color: Ink = Ink.Text, strong: Boolean = true, lines: Int = 1,
    ): Float {
        if (text.isEmpty()) return bottom
        val fit = fit(text, room, size, strong, lines)
        put(fit, x, bottom - fit.high, color)
        return bottom - fit.high
    }

    private fun centered(text: String, cx: Float, y: Float, size: Float, color: Ink, strong: Boolean, room: Float = 200f): Float {
        val fit = fit(text, room, size, strong)
        return put(fit, cx - fit.wide / 2, y, color)
    }

    /** Words that end in the time left to a moment, which the phone counts down by itself. */
    private fun counting(
        text: String, until: Long, x: Float, y: Float, room: Float, size: Float, color: Ink = Ink.Text, strong: Boolean = true,
        lines: Int = 1,
    ): Float {
        val left = until - System.currentTimeMillis()
        if (until <= 0 || left <= 0) return words(text, x, y, room, size, color, strong, lines)
        val fit = fit(text + "00:00", room, size, strong, face = if (strong) clock else Typeface.DEFAULT)
        tile.addView(R.id.member_over, RemoteViews(context.packageName, if (strong) R.layout.member_clock_big else R.layout.member_clock).apply {
            at(x, y, room)
            setChronometer(R.id.member_words, SystemClock.elapsedRealtime() + left, "$text%s", true)
            setChronometerCountDown(R.id.member_words, true)
            setInt(R.id.member_words, "setLayoutDirection", if (rtl) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR)
            setTextViewTextSize(R.id.member_words, TypedValue.COMPLEX_UNIT_PX, fit.size * u)
            paint(R.id.member_words, color)
        })
        return y + fit.high
    }

    private fun label(x: Float = 16f, y: Float = 16f, room: Float = w - 32, lines: Int = 1) =
        if (card.label_tail.isEmpty()) counting(card.label, card.label_until_ms, x, y, room, 15f, Ink.Soft, strong = false, lines)
        else put(named(room, 15f, strong = false), x, y, Ink.Soft)

    /** The label and the words after it on one line: only the name is ever cut. */
    private fun named(room: Float, size: Float, strong: Boolean): Fit {
        val whole = fit(card.label + card.label_tail, room, size, strong, least = 0.8f)
        if (card.label_tail.isEmpty() || whole.lines.getEllipsisCount(0) == 0) return whole
        val brush = whole.lines.paint
        val name = TextUtils.ellipsize(card.label, brush, room * u - 2 - brush.measureText(card.label_tail), TextUtils.TruncateAt.END)
        return fit("$name${card.label_tail}", room, whole.size / grown, strong, least = 1f)
    }

    // Touch

    private fun link(views: RemoteViews, view: Int, token: String, item: String = token, opens: Boolean = true) {
        MemberWidgets.link(context, slot, owner, card.id, token, item, opens)?.let { views.setOnClickPendingIntent(view, it) }
    }

    private fun spot(x: Float, y: Float, wide: Float, high: Float, spoken: String, token: String, item: String = token, opens: Boolean = true) {
        if (token.isEmpty()) return
        val left = x.coerceAtLeast(0f)
        val top = y.coerceAtLeast(0f)
        val right = min(x + wide, w)
        val bottom = min(y + high, h)
        tile.addView(R.id.member_over, RemoteViews(context.packageName, R.layout.member_touch).apply {
            at(left, top, right - left, h - bottom)
            setContentDescription(R.id.member_touch, spoken)
            link(this, R.id.member_touch, token, item, opens)
        })
    }

    private fun opens(row: MemberWidgetRow, x: Float, y: Float, wide: Float, high: Float) {
        if (row.open_token != card.open_token) spot(x, y, wide, high, row.spoken, row.open_token)
    }

    /** The drawn button is 34 to 40 high; its touch area is 48 dp. */
    private fun button(action: MemberWidgetButton?, x: Float, y: Float, wide: Float, high: Float, item: String = card.open_token) {
        if (action == null) return
        panel(x, y, wide, high, high / 2) { it.text }
        val fit = fit(action.text, wide - 34, 15f)
        val start = x + (wide - fit.wide - 22) / 2
        icon(action.icon, start + 8, y + high / 2, 16f, 2.4f) { it.ground }
        put(fit, start + 22, y + (high - fit.high) / 2, Ink.Button)
        val more = max(0f, finger - high) / 2
        spot(x - 4, y - more, wide + 8, high + 2 * more, action.spoken, action.token, item, action.opens_app)
    }

    private fun short(action: MemberWidgetButton) = fit(action.text, 90f, 15f).wide + 54

    /** A row to tick, its touch area from the tile's edge and as high as the row. */
    private fun todo(
        row: MemberWidgetRow, x: Float, y: Float, wide: Float, high: Float, edge: Float, size: Float, detail: Boolean = false, lines: Int = 1,
    ) {
        val middle = y + high / 2
        val text = x + edge + 29
        ring(x + edge + 10, middle, 20f, 1.8f) { it.text }
        val end = if (detail && row.detail.isNotEmpty()) fit(row.detail, 90f, 14f, false) else null
        val room = x + wide - text - (end?.let { it.wide + 11 } ?: 0f)
        val name = fit(row.text, room, size, false, lines, least = 1f)
        put(name, text, middle - name.high / 2)
        end?.let { put(it, x + wide - it.wide, middle - it.high / 2, Ink.Soft) }
        opens(row, text - 4, y, x + wide - text + 4, high)
        row.button?.let { spot(x, y, max(edge + 29, finger), high, it.spoken, it.token, row.open_token, it.opens_app) }
    }

    // The largest text

    /** What stays: the label, the answer and the one button. */
    private fun largest() {
        val room = w - 28
        if (card.drawing == MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_PAPER) return written(14f, 13f, room, h - 26, 21f, 18f, 16f)
        var y = label(14f, 13f, room, lines = 2)
        val figure = card.answer.substringBefore(' ')
        if (figure != card.answer && figure.all(Char::isDigit)) {
            y = words(figure, 14f, y, room, if (small) 47f else 44f)
            y = words(card.answer.substringAfter(' '), 14f, y, room, 17f)
        } else if (card.answer_until_ms > 0) {
            y = counting(card.answer, card.answer_until_ms, 14f, y, room, 34f)
        } else {
            y = words(card.answer, 14f, y, room, if (small) 21f else 24f, lines = 4)
        }
        val action = card.button?.takeIf { it.icon != "Plus" || card.drawing == MemberWidgetDrawing.MEMBER_WIDGET_DRAWING_LEVEL }
        val first = card.rows.firstOrNull { it.main } ?: card.rows.firstOrNull()
        if (action != null) button(action, 14f, h - 13 - 44, room, 44f)
        if (!small && first != null) {
            y = words(card.note, 14f, y, room, 14f, Ink.Soft, false, 2) + 10
            mostRows(y, h - 13 - if (action == null) 0 else 54, action == null)
        } else if (action == null && first != null) {
            above(first.text, 14f, h - 13, room, 15f, lines = 2)
        } else if (action == null && y < h - 40) {
            above(card.note, 14f, h - 13, room, 14f, Ink.Soft, false, 2)
        }
    }

    private class Big(val row: MemberWidgetRow, val tick: Boolean, val text: Fit, val under: Fit?, val high: Float)

    private fun big(row: MemberWidgetRow, whole: Boolean): Big {
        val tick = !row.main && row.button?.icon == "Check"
        val room = w - 28 - if (tick) 36 else 0
        val text = fit(row.text, room, if (large) 18f else 15f, lines = 2)
        val under = if (whole && row.detail.isNotEmpty()) fit(row.detail, room, if (large) 15f else 13f, false) else null
        val high = text.high + (under?.let { it.high + 1 } ?: 0f) + if (row.main && row.button != null) 52 else 0
        return Big(row, tick, text, under, if (tick) max(high, 26f) else high)
    }

    /** As many whole rows as there is room for between [top] and [foot]. One stays even where there is none, if it [must]. */
    private fun mostRows(top: Float, foot: Float, must: Boolean) {
        val gap = if (large) 16 else 10
        var left = foot - top
        val rows = card.rows.map { big(it, true) }.takeWhile { row ->
            left -= row.high
            (left >= 0).also { left -= gap }
        }.ifEmpty { if (must) listOf(big(card.rows[0], false)) else return }
        var y = foot - rows.sumOf { it.high.toDouble() }.toFloat() - gap * (rows.size - 1)
        for (shown in rows) {
            val row = shown.row
            val x = if (shown.tick) 50f else 14f
            if (shown.tick) ring(27f, y + shown.high / 2, 26f, 2.2f) { it.accent }
            val from = put(shown.text, x, y)
            val words = shown.under?.let { put(it, x, from + 1, Ink.Soft) } ?: from
            opens(row, x - 4, y - 4, w - x, words - y + 8)
            row.button?.let {
                if (shown.tick) {
                    spot(0f, y + shown.high / 2 - finger / 2, max(46f, finger), finger, it.spoken, it.token, row.open_token, it.opens_app)
                } else if (row.main) {
                    button(it, 14f, y + shown.high - 44, w - 28, 44f, row.open_token)
                }
            }
            y += shown.high + gap
        }
    }

    // Drawings

    private fun say() {
        words(card.label, 16f, 16f, w - 32, 15f, Ink.Soft, false, 2)
        above(card.answer, 16f, h - 16, w - 32, 20f, lines = 3)
    }

    private fun nextSmall() {
        val face = card.picture
        label(room = w - 32 - (if (face == null) 0f else 40f))
        face?.let { face(it, w - 50, 16f, 34f) }
        val top = above(card.note, 16f, h - 16, w - 32, 15f, Ink.Soft, false, 2)
        val high = fit("0", 50f, 30f).high
        counting(card.answer, card.answer_until_ms, 16f, top - 2 - high, w - 32, 30f)
    }

    private fun nextWide() {
        panel(0f, 0f, 172f, h, 0f)
        val y = label(16f, 16f, 142f)
        words(card.answer, 16f, y + 3, 142f, 24f, lines = 2)
        button(card.button, 16f, h - 52, 142f, 36f)
        val room = w - 226
        val fits = card.rows.map { fit(it.text, room, 14f, false, 2) }
        val gap = if (fits.size > 1) (h - 31 - fits.sumOf { it.high.toDouble() }.toFloat()) / (fits.size - 1) else 0f
        var top = 17f
        card.rows.forEachIndexed { index, row ->
            icon(row.icon, 196f, top + 9, 16f) { it.accent }
            put(fits[index], 212f, top)
            opens(row, 180f, top - gap / 2, w - 180, fits[index].high + gap)
            top += fits[index].high + gap
        }
    }

    private fun countSmall() {
        var y = label()
        y = words(card.answer, 16f, y, w - 32, if (small) 34f else 40f)
        words(card.note, 16f, y + 2, w - 32, 15f, Ink.Soft, false)
        if (small) dots(16f, h - 16, 9, 9f, 5f) else dots(16f, h - 16, 18, 11f, 6f)
    }

    private fun countWide() {
        val left = w - 150 - 26
        var y = label(room = left)
        y = words(card.answer, 16f, y, left, 32f)
        words(card.note, 16f, y + 2, left, 15f, Ink.Soft, false)
        dots(16f, h - 16, 12, 7f, 5f)
        val x = w - 150
        panel(x, 10f, 140f, h - 20, 16f)
        val under = words(card.heading, x + 12, 23f, 118f, 15f)
        val high = min(40f, (h - 16 - under) / 3)
        card.rows.forEachIndexed { index, row ->
            todo(row, x, h - 16 - high * (card.rows.size - index), 134f, high, 12f, 15f)
        }
    }

    private fun birthday() {
        val face = card.picture
        if (face?.image() != null) {
            face(face, w - 82, h - 82, 92f)
        } else if (face != null) {
            val brush = Paint().apply { typeface = strong; textSize = 78f }
            letters(face.initials, w - 14 - brush.measureText(face.initials) / 2, h - 8 - 39, 78f) { it.dim }
        }
        words(card.answer, 16f, label(), w - 32, 32f)
    }

    private fun list() {
        val top = if (small) 16f else 15f
        val count = fit(card.answer, 60f, 17f)
        val end = if (card.button == null) w - 16 else w - 60
        val name = fit(card.label, end - 24 - count.wide, 17f)
        put(name, 16f, top)
        if (card.answer.isNotEmpty()) {
            put(count, if (small) end - count.wide else 24 + name.wide, top, Ink.Soft)
        }
        card.button?.let {
            val middle = top + name.high / 2
            panel(w - 52, middle - 18, 36f, 36f, 18f) { look -> look.text }
            icon(it.icon, w - 34, middle, 18f, 2.6f) { look -> look.ground }
        }
        if (card.rows.isEmpty()) {
            above(card.note, 16f, h - 16, w - 32, 20f)
        } else {
            val foot = if (small) h - 6 else if (card.more.isEmpty()) h - 11 else above(card.more, 45f, h - 11, w - 60, 14f, Ink.Soft, false)
            val head = top + name.high + if (small) 10f else 8f
            val long = small && card.rows.any { fit(it.text, w - 59, 16f, false, least = 1f).lines.getEllipsisCount(0) > 0 }
            val rows = if (long) card.rows.take(2) else card.rows
            val high = if (long) min(60f, (foot - head) / 2) else min(44f, (foot - head) / 3)
            val from = if (small) head else foot - high * rows.size
            rows.forEachIndexed { index, row -> todo(row, 0f, from + high * index, w - 14, high, 16f, 16f, !small, if (long) 2 else 1) }
        }
        card.button?.let { spot(w - 34 - finger / 2, 0f, finger, finger, it.spoken, it.token, card.open_token, it.opens_app) }
    }

    private fun level() {
        val high = h * card.percent / 100 + 8
        shape { look ->
            save()
            translate(0f, h - high)
            scale(w / 158, w / 158)
            val wave = Path().apply {
                moveTo(0f, 10f)
                cubicTo(20f, 0f, 38f, 0f, 58f, 8f)
                cubicTo(78f, 16f, 98f, 16f, 118f, 8f)
                cubicTo(138f, 0f, 148f, 2f, 158f, 6f)
                lineTo(158f, h + 20)
                lineTo(0f, h + 20)
                close()
            }
            drawPath(wave, fill(look.panel))
            restore()
        }
        words(card.answer, 16f, label(), w - 32, 32f)
        button(card.button, 16f, h - 52, w - 32, 36f)
    }

    private fun medicines() {
        val top = words(card.answer, 16f, label() + 1, w - 32, 22f)
        val room = h - (if (card.button == null) 16 else 52) - top
        val grow = ((room - 10) / 34).coerceIn(1f, 1.5f)
        val count = card.doses.size
        val wide = min(36 * grow, (w - 32 - 6 * (count - 1)) / max(1, count))
        val high = min(18 * grow, wide * 0.66f)
        val times = card.doses.map { fit(it.label, wide + 6, 12 * min(grow, 1.2f), false) }
        val y = top + (room - high - 2 - (times.maxOfOrNull { it.high } ?: 0f)) / 2
        val step = if (count > 1) (w - 32 - wide) / (count - 1) else 0f
        card.doses.forEachIndexed { index, dose ->
            val x = 16 + step * index
            pill(dose.state, x, y, wide, high)
            put(times[index], x + (wide - times[index].wide) / 2, y + high + 2, Ink.Soft)
        }
        button(card.button, 16f, h - 52, w - 32, 36f)
    }

    private fun pill(state: MemberWidgetDoseState, x: Float, y: Float, wide: Float, high: Float) {
        val middle = x + wide / 2
        val half = high / 2
        val bold = high / 20
        when (state) {
            MemberWidgetDoseState.MEMBER_WIDGET_DOSE_STATE_TAKEN -> {
                panel(x, y, wide, high, half) { it.text }
                icon("Check", middle, y + half, 15 * bold, 3.4f) { it.ground }
            }
            MemberWidgetDoseState.MEMBER_WIDGET_DOSE_STATE_NOW -> {
                panel(x, y, wide, high, half) { it.accent }
                shape { look ->
                    val end = Path().apply {
                        val round = floatArrayOf(0f, 0f, half, half, half, half, 0f, 0f)
                        addRoundRect(middle, y, x + wide, y + high, round, Path.Direction.CW)
                    }
                    drawPath(end, fill(look.text))
                }
            }
            else -> shape { look ->
                val color = if (state == MemberWidgetDoseState.MEMBER_WIDGET_DOSE_STATE_DUE) look.accent else look.bar
                val edge = 1.8f * bold
                val inside = edge / 2
                drawRoundRect(
                    x + inside, y + inside, x + wide - inside, y + high - inside, half - inside, half - inside, line(color, edge),
                )
                if (state == MemberWidgetDoseState.MEMBER_WIDGET_DOSE_STATE_SKIPPED) {
                    drawLine(middle - 6 * bold, y + half, middle + 6 * bold, y + half, line(color, 2.2f * bold))
                } else {
                    drawLine(middle, y + inside, middle, y + high - inside, line(color, edge))
                }
            }
        }
    }

    private fun ring() {
        val cx = w / 2
        val cy = h / 2
        val radius = min(w, h) / 2 - 16 - 7
        shape { look ->
            drawCircle(cx, cy, radius, line(look.dim, 14f))
            drawArc(cx - radius, cy - radius, cx + radius, cy + radius, -90f, 3.6f * card.percent, false, line(look.accent, 14f))
        }
        val room = 2 * radius - 24
        val answer = fit(card.answer, room, 24f)
        val name = fit(card.label, room - 4, 13f, false)
        val note = if (card.note.isEmpty()) null else fit(card.note, room - 8, 12f, false)
        var y = cy - (answer.high + name.high + (note?.high ?: 0f)) / 2
        for ((line, color) in listOf(answer to Ink.Text, name to Ink.Soft, note to Ink.Soft)) {
            if (line != null) y = put(line, cx - line.wide / 2, y, color)
        }
    }

    private val bars get() = card.bars.map { DayBar(if (it.value_ == 0) null else it.value_ / 100f, it.label, it.now) }

    private fun sleep() {
        moon(w - 32, 34f, 17f, listOf(Triple(-40f, -10f, 1.6f), Triple(16f, 32f, 1.6f)))
        words(card.answer, 16f, label(room = w - 76), w - 32, 30f)
        shape { dayBars(RectF(16f, h - 72, w - 16, h - 16), bars, it, width = 13f) }
    }

    private fun spending() {
        val left = w - 188
        val y = label(room = left)
        if (card.answer.isEmpty()) {
            words(card.note, 16f, y + 3, left - 16, 22f, lines = 3)
        } else {
            words(card.answer, 16f, y, left - 8, 32f)
            above(card.note, 16f, h - 16, left - 20, 14f, Ink.Soft, false, 2)
        }
        var middles = emptyList<Float>()
        shape { middles = dayBars(RectF(w - 180, h - 132, w - 16, h - 32), bars, it) }
        card.bars.forEachIndexed { index, bar ->
            centered(bar.label, middles[index], h - 29, 12f, if (bar.now) Ink.Text else Ink.Soft, bar.now)
        }
    }

    private fun touch() {
        card.picture?.let { face(it, 16f, 16f, 42f) }
        val whole = fit(card.label, w - 84, 20f, least = 0.8f)
        val name = if (whole.lines.getEllipsisCount(0) == 0) whole else fit(card.label, w - 84, 17f, lines = 2)
        put(name, 68f, 37 - name.high / 2)
        words(card.note, 16f, 64f, w - 32, 14f, Ink.Soft, false, 2)
        button(card.button, 16f, h - 52, w - 32, 36f)
    }

    private fun photo() {
        val strip = context.getColor(R.color.centraid_surface_tile)
        val name = named(w - 32, 15f, strong = true)
        val high = if (card.label.isEmpty()) 0f else name.high + 25
        shape { drawColor(strip) }
        card.picture?.image()?.let { crop(it, 0f, 0f, w, h) }
        if (card.label.isEmpty()) return
        panel(0f, h - high, w, high + 1, 0f) { strip }
        put(name, 16f, h - high + 12, Ink.White)
    }

    private fun note() {
        shape { look ->
            val under = Path().apply { moveTo(w, h - 40); lineTo(w, h); lineTo(w - 40, h); close() }
            val fold = Path().apply {
                moveTo(w - 40, h)
                lineTo(w - 40, h - 28)
                quadTo(w - 40, h - 40, w - 28, h - 40)
                lineTo(w, h - 40)
                close()
            }
            drawPath(under, fill(look.bar))
            drawPath(fold, fill(look.panel))
        }
        written(16f, 16f, w - (if (small) 32 else 56), h - 16 - (if (small) 40 else 16), 20f, 18f, 16f, 14f)
    }

    /** The whole note in the largest of the [sizes] that fits. One that is too long fades out at the end. */
    private fun written(x: Float, y: Float, wide: Float, space: Float, vararg sizes: Float) {
        val fit = sizes.asSequence().map { fit(card.answer, wide, it, lines = Int.MAX_VALUE) }.firstOrNull { it.high <= space }
        if (fit != null) {
            put(fit, x, y)
            return
        }
        val size = sizes.last()
        val long = fit(card.answer, wide, size, lines = Int.MAX_VALUE).lines
        val shown = (0 until long.lineCount).count { long.getLineBottom(it) / u <= space }.coerceAtLeast(1)
        put(fit(card.answer.take(long.getLineEnd(shown - 1)).trimEnd(), wide, size, lines = shown), x, y)
        fade(x - 2, y + long.getLineTop(shown - 1) / u, wide + 4, y + long.getLineBottom(shown - 1) / u)
    }

    /** Lets the last line of a note that goes on run out into the paper. */
    private fun fade(x: Float, top: Float, wide: Float, bottom: Float) = shape { look ->
        val clear = look.ground and 0x00FFFFFF
        val brush = Paint().apply { shader = LinearGradient(0f, top - 4, 0f, bottom, clear, look.ground, Shader.TileMode.CLAMP) }
        drawRect(x, top - 4, x + wide, bottom, brush)
    }

    private fun document() {
        val name = fit(card.label, w - 32, 15f, lines = 2)
        val high = name.high + 23
        val page = h - high - 18 + 10
        panel(20f, 18f, w - 40, page, 10f) { 0xFFFFFFFF.toInt() }
        val image = card.picture?.image()
        if (image != null) {
            crop(image, 20f, 18f, w - 40, page, top = true, round = 10f)
        } else {
            panel(32f, 30f, 58f, 9f, 4f) { 0xFF85807A.toInt() }
            for (i in 0..3) panel(32f, 46f + 12 * i, if (i == 3) 60f else w - 64, 5f, 2.5f) { 0xFFECE9E4.toInt() }
        }
        if (card.tone == MemberWidgetTone.MEMBER_WIDGET_TONE_QUIET) {
            shape { drawRoundRect(20f, 18f, w - 20, 18 + page, 10f, 10f, line(it.panel, 1.5f)) }
        }
        panel(0f, h - high, w, high + 1, 0f)
        put(name, 16f, h - high + 11)
    }

    private fun day() {
        val top = 18f
        var y = when (card.sky) {
            MemberWidgetSky.MEMBER_WIDGET_SKY_SUN -> {
                shape { drawCircle(w - 62, 66f, 40f, fill(it.panel)) }
                words(card.answer, 16f, top, w - 32, 26f)
            }
            MemberWidgetSky.MEMBER_WIDGET_SKY_MOON -> {
                moon(w - 52, 52f, 26f, listOf(Triple(-60f, -18f, 2f), Triple(-40f, 34f, 2f), Triple(32f, 46f, 2f)))
                words(card.answer, 16f, top, w - 120, 30f)
            }
            else -> counting(card.answer, card.answer_until_ms, 16f, top, w - 32, 46f)
        }
        val clear = card.sky == MemberWidgetSky.MEMBER_WIDGET_SKY_UNSPECIFIED
        words(card.note, 16f, y + 2, if (clear) w - 32 else 200f, 15f, Ink.Soft, false, 2)
        y = h - 16
        val spare = (h - 354).coerceIn(0f, 140f)
        for ((index, row) in card.rows.withIndex().reversed()) {
            if (row.main) {
                y = mainRow(row, y)
            } else {
                dayRow(row, y - 38, 38f)
                y -= 38 + spare * 0.12f + if (index == 1) 12 else 9
            }
        }
        card.ribbon?.let { ribbon(y - 48 - spare * 0.25f) }
    }

    private fun mainRow(row: MemberWidgetRow, bottom: Float): Float {
        val action = row.button
        val face = row.picture
        val end = if (action == null) 28f else short(action) + 39
        val x = 28f + if (face == null) 0f else 55f
        val title = fit(row.text, w - x - end, 18f)
        val under = if (row.detail.isEmpty()) null else fit(row.detail, w - x - end, 14f, false)
        val tall = title.high + (under?.let { it.high + 1 } ?: 0f)
        val high = maxOf(tall, if (action == null) 0f else 40f, if (face == null) 0f else 44f) + 24
        val top = bottom - high
        panel(16f, top, w - 32, high, 18f)
        face?.let { face(it, 28f, top + (high - 44) / 2, 44f) { look -> look.ground } }
        val from = put(title, x, top + (high - tall) / 2)
        under?.let { put(it, x, from + 1, Ink.Soft) }
        opens(row, 16f, top, w - 16 - end, high)
        action?.let { button(it, w - 28 - short(it), top + (high - 40) / 2, short(it), 40f, row.open_token) }
        return top
    }

    private fun dayRow(row: MemberWidgetRow, top: Float, high: Float) {
        val action = row.button
        val tick = action?.icon == "Check"
        val middle = top + high / 2
        val face = row.picture
        when {
            tick -> ring(34f, middle, 28f, 2.2f) { it.accent }
            face != null -> face(face, 16f, middle - 18, 36f)
            else -> {
                panel(16f, middle - 18, 36f, 36f, 18f)
                icon(row.icon, 34f, middle, 19f, 2.2f) { it.accent }
            }
        }
        val room = w - 79 - if (action == null || tick) 0f else short(action) + 11
        val title = fit(row.text, room, 16f)
        val under = if (row.detail.isEmpty()) null else fit(row.detail, room, 14f, false)
        val from = put(title, 63f, middle - (title.high + (under?.let { it.high + 1 } ?: 0f)) / 2)
        under?.let { put(it, 63f, from + 1, Ink.Soft) }
        opens(row, 58f, top - 4, room + 5, high + 8)
        if (action != null && tick) {
            spot(34 - finger / 2, middle - finger / 2, finger, finger, action.spoken, action.token, row.open_token, action.opens_app)
        } else if (action != null) {
            button(action, w - 16 - short(action), middle - 17, short(action), 34f, row.open_token)
        }
    }

    private fun ribbon(top: Float) {
        val day = card.ribbon ?: return
        val wide = w - 32
        fun at(thousandth: Int) = 16 + wide * thousandth / 1000
        shape { look ->
            drawRoundRect(16f, top + 8, 16 + wide, top + 18, 5f, 5f, fill(look.dim))
            for (event in day.events) {
                val start = at(event.start)
                drawRoundRect(start, top + 8, max(start + 10, at(event.end)), top + 18, 5f, 5f, fill(look.soft))
            }
            day.now?.let { drawRoundRect(at(it) - 2, top + 2, at(it) + 2, top + 24, 2f, 2f, fill(look.accent)) }
        }
        day.hours.forEachIndexed { index, hour -> centered(hour, at(125 + 250 * index), top + 25, 12f, Ink.Soft, false) }
    }

    private fun table() {
        val action = card.button
        val title = fit(card.label, w - 40 - (action?.let(::short) ?: 0f), 17f)
        put(title, 16f, 16f)
        action?.let { button(it, w - 16 - short(it), 16 + title.high / 2 - 17, short(it), 34f) }
        val foot = if (card.more.isEmpty()) h - 14 else above(card.more, 100f, h - 14, w - 116, 14f, Ink.Soft, false)
        val head = 16 + title.high + 12
        val high = min(if (large) 34f else 30f, (foot - head) / max(1, card.rows.size))
        val from = if (large) head else foot - high * card.rows.size
        card.rows.forEachIndexed { index, row ->
            val y = from + high * index
            val word = fit(row.detail, 74f, 15f, false)
            put(word, 16f, y + (high - word.high) / 2, Ink.Soft)
            val text = fit(row.text, w - 116, 15f)
            put(text, 100f, y + (high - text.high) / 2)
            opens(row, 0f, y, w, high)
        }
    }
}
