package org.centraid.android.glance

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.drawable.Icon
import android.os.Build
import android.util.TypedValue
import android.widget.FrameLayout
import android.widget.RemoteViews
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import centraid.core.v1.MemberWidgetCard
import centraid.core.v1.MemberWidgetLine
import centraid.core.v1.MemberWidgetStyle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.centraid.android.R
import org.centraid.android.kit.decodeContentPicture
import org.centraid.android.kit.iconPaths
import org.centraid.android.room.LocalRoomPhotoContentResolver
import org.centraid.android.room.RoomClient
import org.centraid.design.KitWords
import java.util.UUID
import kotlin.math.roundToInt

private fun Collection<MemberWidgetCard>.images() = flatMap { card ->
    card.lines.filter { it.style == MemberWidgetStyle.MEMBER_WIDGET_STYLE_PHOTO }.map { it.photo_id }
}.filter(String::isNotEmpty).distinct()

private suspend fun pictures(context: Context, paths: Map<String, String>): Map<String, Bitmap> =
    withContext(Dispatchers.IO) {
        paths.mapNotNull { (id, path) ->
            val image = decodeContentPicture(context.contentResolver, path, 384)?.asAndroidBitmap()
            image?.takeIf { it.width <= 384 && it.height <= 384 }?.let { id to it }
        }.toMap()
    }

internal suspend fun widgetPictures(context: Context, rooms: RoomClient, cards: Collection<MemberWidgetCard>): Map<String, Bitmap> {
    val photos = cards.images()
    if (photos.isEmpty()) return emptyMap()
    val key = UUID.randomUUID().toString()
    rooms.activatePhotoResolutionScope(key)
    return try {
        pictures(context, rooms.resolveTilePaths(key, photos).orEmpty())
    } finally {
        rooms.clearPhotoResolutionScope(key)
    }
}

@Composable
internal fun MemberPreview(card: MemberWidgetCard, modifier: Modifier) {
    val context = LocalContext.current
    val resolver = LocalRoomPhotoContentResolver.current
    val photos = listOf(card).images()
    val images by produceState(emptyMap<String, Bitmap>(), photos, resolver.scopeKey) {
        value = if (photos.isEmpty()) emptyMap() else pictures(context, resolver.resolveTiles(photos).orEmpty())
    }
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        AndroidView(
            factory = { FrameLayout(it) },
            modifier = Modifier.widthIn(max = if (card.size.value == 1) 158.dp else 338.dp)
                .fillMaxWidth().height(if (card.size.value == 3) 354.dp else 158.dp)
                .clearAndSetSemantics { contentDescription = card.spoken },
        ) { host ->
            val views = MemberViews.draw(context, card, images, "", 0)
            host.removeAllViews()
            host.addView(views.apply(context, host))
        }
    }
}

internal object MemberViews {
    fun empty(context: Context, slot: Int, missing: Boolean): RemoteViews =
        RemoteViews(context.packageName, R.layout.member_placeholder).apply {
            if (slot > 0) {
                val choose = Intent(context, ChooseWidgetActivity::class.java)
                    .setAction(android.appwidget.AppWidgetManager.ACTION_APPWIDGET_CONFIGURE)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    .putExtra(MemberWidgets.SLOT, slot)
                setTextViewText(R.id.member_placeholder, if (missing) KitWords.WIDGET_CHOOSE_ANOTHER else KitWords.WIDGET_CHOOSE)
                setOnClickPendingIntent(
                    R.id.member_placeholder, PendingIntent.getActivity(context, slot, choose, PendingIntent.FLAG_IMMUTABLE),
                )
            }
        }

    fun draw(context: Context, card: MemberWidgetCard, images: Map<String, Bitmap>, owner: String, slot: Int): RemoteViews {
        if (card.size.value !in 1..3 || card.lines.size > 6 || card.lines.any { it.style.value !in 1..7 }) {
            return empty(context, slot, true)
        }
        val single = card.lines.singleOrNull()
        val small = card.size.value == 1
        val photo = single?.let { images[it.photo_id] }
        fun RemoteViews.link(view: Int, token: String, item: String = token, navigation: Boolean = true) {
            MemberWidgets.link(context, slot, owner, card.id, token, item, navigation)?.let { setOnClickPendingIntent(view, it) }
        }
        val body = RemoteViews(context.packageName, R.layout.member_widget).apply {
            link(R.id.member_base, card.open_token)
            show(R.id.member_card, photo == null)
            show(R.id.member_image, photo != null)
            show(R.id.member_caption, photo != null)
            if (photo != null) {
                setImageViewBitmap(R.id.member_image, photo)
                setTextViewText(R.id.member_caption, card.title)
                describe(R.id.member_caption, card.spoken)
                return@apply
            }
            setTextViewText(R.id.member_title, card.title)
            setTextViewText(R.id.member_subtitle, card.subtitle)
            show(R.id.member_subtitle, card.subtitle.isNotEmpty())
            if (small) {
                setTextViewTextSize(R.id.member_title, TypedValue.COMPLEX_UNIT_SP, 14f)
                if (single != null) {
                    show(R.id.member_glyph, true)
                    glyph(context, R.id.member_glyph, single.icon, false)
                    val ink = colors(single.icon).first
                    if (Build.VERSION.SDK_INT >= 31) setColor(R.id.member_title, "setTextColor", ink)
                    else setTextColor(R.id.member_title, context.getColor(ink))
                }
            }
            show(R.id.member_add, card.button != null)
            card.button?.let {
                describe(R.id.member_add, it.spoken)
                link(R.id.member_add, it.token, card.open_token, it.opens_app)
            }
            show(R.id.member_more, card.more.isNotEmpty())
            setTextViewText(R.id.member_more, card.more)
            removeAllViews(R.id.member_rows)
            for (line in card.lines) {
                val row = line(context, card, line, images)
                row.link(R.id.member_row, line.open_token)
                val button = line.button
                if (button != null) {
                    val id = when {
                        line.style == MemberWidgetStyle.MEMBER_WIDGET_STYLE_LIST -> R.id.member_mark
                        single != null && line.style == MemberWidgetStyle.MEMBER_WIDGET_STYLE_NUMBER -> R.id.member_below
                        else -> R.id.member_button
                    }
                    row.show(id, true)
                    if (id == R.id.member_mark) row.setImageViewResource(id, R.drawable.glance_ring)
                    else row.setTextViewText(id, if (line.icon == "Glass") "+ " + button.text else button.text)
                    row.describe(id, button.spoken)
                    row.link(id, button.token, line.open_token, button.opens_app)
                }
                addView(R.id.member_rows, row)
            }
        }
        return RemoteViews(context.packageName, R.layout.member_frame).apply {
            removeAllViews(R.id.member_frame)
            addView(R.id.member_frame, body)
        }
    }

    private fun line(context: Context, card: MemberWidgetCard, line: MemberWidgetLine, images: Map<String, Bitmap>): RemoteViews =
        RemoteViews(context.packageName, R.layout.member_line).apply {
            val single = card.lines.size == 1
            val type = line.style
            val compact = card.size.value == 1
            val metric = single && (
                type == MemberWidgetStyle.MEMBER_WIDGET_STYLE_NUMBER ||
                    type == MemberWidgetStyle.MEMBER_WIDGET_STYLE_COUNTDOWN || line.percent != null
                )
            if (type == MemberWidgetStyle.MEMBER_WIDGET_STYLE_ROW && !compact) {
                show(R.id.member_mark, true)
                glyph(context, R.id.member_mark, line.icon, true)
            }
            if (type == MemberWidgetStyle.MEMBER_WIDGET_STYLE_PHOTO) {
                images[line.photo_id]?.let {
                    show(R.id.member_mark, true)
                    setImageViewBitmap(R.id.member_mark, it)
                }
            }
            describe(R.id.member_row, line.spoken)
            show(R.id.member_text, !single || line.text != card.title || (line.detail.isEmpty() && line.percent == null))
            val value = android.text.SpannableStringBuilder(line.text)
            if (line.unit.isNotEmpty()) {
                value.append(" ").append(line.unit, android.text.style.RelativeSizeSpan(0.62f), android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            if (type != MemberWidgetStyle.MEMBER_WIDGET_STYLE_LIST &&
                type != MemberWidgetStyle.MEMBER_WIDGET_STYLE_TEXT && value.isNotEmpty()
            ) {
                value.setSpan(android.text.style.StyleSpan(android.graphics.Typeface.BOLD), 0, value.length, 0)
            }
            setTextViewText(R.id.member_text, value)
            if (metric) setTextViewTextSize(R.id.member_text, TypedValue.COMPLEX_UNIT_SP, 24f)
            setInt(R.id.member_text, "setMaxLines", when {
                type == MemberWidgetStyle.MEMBER_WIDGET_STYLE_TEXT && single -> if (compact) 5 else 8
                metric -> 2
                else -> 1
            })
            val due = type == MemberWidgetStyle.MEMBER_WIDGET_STYLE_LIST && !compact && line.detail.isNotEmpty()
            if (due) {
                show(R.id.member_due, true)
                setTextViewText(R.id.member_due, line.detail)
            }
            show(R.id.member_detail, !due && line.detail.isNotEmpty() && (!single || line.detail != card.title))
            setTextViewText(R.id.member_detail, line.detail)
            if (single) setInt(R.id.member_detail, "setMaxLines", 2)
            line.percent?.takeIf { it in 0..100 }?.let {
                show(R.id.member_progress, true)
                setProgressBar(R.id.member_progress, 100, it, false)
            }
        }

    private fun colors(key: String) = when (key) {
            "Calendar" -> R.color.centraid_app_calendar_text to R.color.centraid_app_calendar_tint
            "Gift" -> R.color.centraid_app_people_text to R.color.centraid_app_people_tint
            "FileText" -> R.color.centraid_app_notes_text to R.color.centraid_app_notes_tint
            "Image" -> R.color.centraid_app_photos_text to R.color.centraid_app_photos_tint
            "Coin", "Flag" -> R.color.centraid_app_money_text to R.color.centraid_app_money_tint
            "Pill", "Glass" -> R.color.centraid_app_health_text to R.color.centraid_app_health_tint
            else -> R.color.centraid_app_reminders_text to R.color.centraid_app_reminders_tint
        }

    private fun RemoteViews.glyph(context: Context, view: Int, key: String, tile: Boolean) {
        if (Build.VERSION.SDK_INT < 31) {
            setImageViewBitmap(view, icon(context, key, tile))
            return
        }
        fun themed(night: Int): Icon {
            val style = context.createConfigurationContext(Configuration().apply { uiMode = night })
            return Icon.createWithBitmap(icon(style, key, tile))
        }
        setIcon(view, "setImageIcon", themed(Configuration.UI_MODE_NIGHT_NO), themed(Configuration.UI_MODE_NIGHT_YES))
    }

    private fun icon(context: Context, key: String, tile: Boolean): Bitmap {
        val (ink, fill) = colors(key)
        val density = context.resources.displayMetrics.density
        val edge = ((if (tile) 32 else 18) * density).roundToInt()
        val image = Bitmap.createBitmap(edge, edge, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(image)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        paint.color = context.getColor(fill)
        canvas.scale(density, density)
        if (tile) canvas.drawRoundRect(0f, 0f, 32f, 32f, 10f, 10f, paint)
        if (tile) canvas.translate(7f, 7f)
        canvas.scale(0.75f, 0.75f)
        paint.color = context.getColor(ink)
        paint.strokeWidth = 2f
        paint.strokeJoin = Paint.Join.ROUND
        paint.strokeCap = Paint.Cap.ROUND
        for ((path, filled) in iconPaths(key)) {
            paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
            canvas.drawPath(path.asAndroidPath(), paint)
        }
        return image
    }
}
