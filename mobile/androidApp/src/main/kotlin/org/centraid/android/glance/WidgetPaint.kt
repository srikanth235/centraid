package org.centraid.android.glance

import android.content.Context
import org.centraid.design.WidgetGround

internal class WidgetPaint(
    val ground: Int, val panel: Int, val text: Int, val soft: Int, val accent: Int, val dim: Int, val bar: Int,
)

@Suppress("UNUSED_PARAMETER")
internal fun widgetPaint(context: Context, name: String): WidgetPaint {
    val set = WidgetGround.all[name] ?: WidgetGround.all.getValue("blue")
    return WidgetPaint(set.ground, set.panel, set.text, set.soft, set.accent, set.dim, set.bar)
}
