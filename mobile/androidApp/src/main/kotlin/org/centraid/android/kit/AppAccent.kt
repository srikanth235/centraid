package org.centraid.android.kit

import android.content.Context
import android.content.res.Configuration
import androidx.annotation.ColorRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import org.centraid.android.R
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidDark
import org.centraid.design.CentraidGeometry

/**
 * A COLOUR RESOURCE IN THE SCHEME THE MEMBER CHOSE (#1173).
 *
 * `colorResource` resolves against the phone's night mode, but the member may have forced the
 * other appearance (`CentraidTheme(dark = ...)`), so the resource is read from a configuration
 * that says which scheme is drawn. Only the colour is read this way: the context every other
 * call sees is untouched, because an activity-bound effect needs the real one.
 */
@Composable
internal fun centraidResource(@ColorRes id: Int): Color {
    val colors = LocalSchemeColors.current ?: rememberSchemeColors()
    return colors.color(id, centraidDark())
}

internal val LocalSchemeColors = staticCompositionLocalOf<SchemeColors?> { null }

@Composable
internal fun rememberSchemeColors(): SchemeColors {
    val context = LocalContext.current
    val configuration = LocalConfiguration.current
    return remember(context, configuration) { SchemeColors(context) }
}

internal class SchemeColors(context: Context) {
    private val light by lazy { context.inScheme(false) }
    private val dark by lazy { context.inScheme(true) }

    fun color(@ColorRes id: Int, night: Boolean): Color = Color((if (night) dark else light).getColor(id))
}

private fun Context.inScheme(dark: Boolean): Context {
    val night = if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
    if ((resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == night) return this
    val config = Configuration(resources.configuration)
    config.uiMode = (config.uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or night
    return createConfigurationContext(config)
}

/**
 * AN APP'S COLOUR, as the three values the design gives it. The one hook for every screen that
 * wears an app: `appAccent("calendar")`. The shell's places (`home`, `chat`, `backup`) and any id
 * this table does not know wear no colour of their own: the native ink.
 *
 * - [fill] is the colour under white glyphs: the filled `+`, a button, a selected state. In dark
 *   it is the deeper value, so white on it stays 4.5:1 or more.
 * - [text] is the colour as text or an icon on the page or a card: a title, a star, a link. In
 *   light it equals [fill].
 * - [tile] is the bright colour on a tile or an icon where the accent is not that (Notes'
 *   yellow). It does not change in dark.
 *
 * - [tint] is the pale ground of the app's own chip (`TONE_ACCENT`) under [text]; the shell's is
 *   the lichen `accentTint`, which [wash] returns for it as on iPhone.
 *
 * Stars use [text], never amber: amber only means a state.
 */
@Immutable
public data class AppAccent(val appId: String, val fill: Color, val text: Color, val tile: Color, val tint: Color? = null, val onFill: Color = Color.White) {
    /** The tint behind an app's glyph: the fill at the icon chip's own strength. */
    public fun wash(dark: Boolean): Color {
        if (appId.isEmpty() && tint != null) return tint
        return fill.copy(alpha = (if (dark) CentraidGeometry.ICON_CHIP_TINT_DARK else CentraidGeometry.ICON_CHIP_TINT_LIGHT).toFloat())
    }
}

@Composable
public fun appAccent(appId: String): AppAccent {
    val ids = accentResources(appId)
    if (ids.isEmpty()) {
        val ink = centraidColor("accent")
        return AppAccent(appId, ink, ink, ink, tint = centraidColor("accentTint"), onFill = centraidColor("onAccent"))
    }
    return AppAccent(
        appId = appId,
        fill = centraidResource(ids[0]),
        text = centraidResource(ids[1]),
        tile = centraidResource(ids[2]),
        tint = ids.getOrNull(3)?.let { centraidResource(it) },
    )
}

/** The accent of the app the view is drawn in, stated once by an app's place. */
public val LocalAppAccentId = compositionLocalOf { "" }

/** The accent in force: the enclosing place's app, or the shell's. */
@Composable
public fun appAccent(): AppAccent = appAccent(LocalAppAccentId.current)

/** The fill, text, tile and tint resources for an app id; none for the shell, which wears the native accent. */
private fun accentResources(appId: String): IntArray = when (appId) {
    "calendar" -> intArrayOf(R.color.centraid_app_calendar, R.color.centraid_app_calendar_text, R.color.centraid_app_calendar_tile, R.color.centraid_app_calendar_tint)
    "docs" -> intArrayOf(R.color.centraid_app_docs, R.color.centraid_app_docs_text, R.color.centraid_app_docs_tile, R.color.centraid_app_docs_tint)
    "health" -> intArrayOf(R.color.centraid_app_health, R.color.centraid_app_health_text, R.color.centraid_app_health_tile, R.color.centraid_app_health_tint)
    "locker" -> intArrayOf(R.color.centraid_app_locker, R.color.centraid_app_locker_text, R.color.centraid_app_locker_tile, R.color.centraid_app_locker_tint)
    "money" -> intArrayOf(R.color.centraid_app_money, R.color.centraid_app_money_text, R.color.centraid_app_money_tile, R.color.centraid_app_money_tint)
    "notes" -> intArrayOf(R.color.centraid_app_notes, R.color.centraid_app_notes_text, R.color.centraid_app_notes_tile, R.color.centraid_app_notes_tint)
    "people" -> intArrayOf(R.color.centraid_app_people, R.color.centraid_app_people_text, R.color.centraid_app_people_tile, R.color.centraid_app_people_tint)
    "photos" -> intArrayOf(R.color.centraid_app_photos, R.color.centraid_app_photos_text, R.color.centraid_app_photos_tile, R.color.centraid_app_photos_tint)
    "reminders" -> intArrayOf(R.color.centraid_app_reminders, R.color.centraid_app_reminders_text, R.color.centraid_app_reminders_tile, R.color.centraid_app_reminders_tint)
    else -> intArrayOf()
}
