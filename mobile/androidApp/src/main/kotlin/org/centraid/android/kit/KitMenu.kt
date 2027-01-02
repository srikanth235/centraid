package org.centraid.android.kit

import android.graphics.drawable.ColorDrawable
import android.view.WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM
import android.view.WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.PopupProperties
import org.centraid.design.CentraidScale

/** The menu row's height: the 44 of the boards inside Android's 48 dp hit area. */
internal val KIT_MENU_ROW = 48.dp

/** The column a tick or a glyph stands in, before the words. */
internal val KIT_MENU_LEAD = 20.dp

private val LEAD_GAP = 12.dp

/** Where words start when a menu has that column. */
internal val KIT_MENU_WORDS = 16.dp + KIT_MENU_LEAD + LEAD_GAP

/**
 * THE KIT MENU (`FilterMenu.dc.html`, behaviour.md): every Android menu (the funnel, "…", a row's
 * long-press) on the card radius and the card's soft surface with a hairline and a low shadow, rather than
 * Material's near-square, hard-shadowed menu. It opens under its anchor, so it never covers the title,
 * and it dims the page behind it as the boards do ([MenuScrim]). One opened [overKeyboard] leaves the keyboard up.
 */
@Composable
internal fun KitMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    containerColor: Color = Surface.card,
    overKeyboard: Boolean = false,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (expanded) MenuScrim()
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier.widthIn(min = 200.dp, max = 280.dp),
        offset = DpOffset(0.dp, 6.dp),
        properties = PopupProperties(if (overKeyboard) FLAG_LAYOUT_NO_LIMITS or FLAG_ALT_FOCUSABLE_IM else FLAG_LAYOUT_NO_LIMITS),
        shape = RoundedCornerShape(CentraidScale.cardRadius.dp),
        containerColor = containerColor,
        tonalElevation = 0.dp,
        shadowElevation = 4.dp,
        border = BorderStroke(KitGeometry.HAIRLINE, Surface.border),
        content = content,
    )
}

/** The whole row opens the choice, but the popup belongs at its trailing arrow.
 * Keep the row height so the menu still clears the control above and below. */
@Composable
internal fun BoxScope.KitChoiceMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    Box(Modifier.matchParentSize().wrapContentWidth(Alignment.End)) {
        KitMenu(expanded, onDismissRequest, Modifier.menuTestIds(), content = content)
    }
}

@Composable
private fun MenuScrim() {
    val scrim = sheetScrim.toArgb()
    val window = LocalView.current.rootView
    DisposableEffect(window, scrim) {
        val dim = ColorDrawable(scrim).apply { setBounds(0, 0, window.width, window.height) }
        window.overlay.add(dim)
        onDispose { window.overlay.remove(dim) }
    }
}

/** One row of [KitMenu]; `leadingIcon` is the check column or the row's glyph, absent otherwise. */
@Composable
internal fun KitMenuItem(
    text: @Composable () -> Unit,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    leadingIcon: (@Composable () -> Unit)? = null,
    trailingIcon: (@Composable () -> Unit)? = null,
    enabled: Boolean = true,
) {
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = KIT_MENU_ROW)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(LEAD_GAP),
    ) {
        CompositionLocalProvider(LocalContentColor provides if (enabled) Surface.ink else Surface.meta) {
            ProvideTextStyle(kitTextStyle(KitType.Row)) {
                leadingIcon?.let { Box(Modifier.size(KIT_MENU_LEAD), contentAlignment = Alignment.Center) { it() } }
                Box(Modifier.weight(1f)) { text() }
                trailingIcon?.invoke()
            }
        }
    }
}

/** The check column's mark: a tick when `checked`, the column's empty width otherwise. */
@Composable
internal fun KitMenuCheck(checked: Boolean) {
    if (checked) CentraidIcon("Check", tint = Surface.ink, size = 16.dp) else Spacer(Modifier.size(KIT_MENU_LEAD))
}

/** A selectable option always reserves its check column. The popup owns when to dismiss. */
@Composable
internal fun KitMenuOption(
    label: String,
    checked: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    KitMenuItem(
        text = { KitText(label, KitType.Row, Surface.ink) },
        leadingIcon = { KitMenuCheck(checked) },
        modifier = modifier.semantics { selected = checked },
        onClick = onClick,
    )
}

/** One thing to do, its glyph before its name; what destroys is red. */
@Composable
internal fun KitMenuAction(
    label: String,
    icon: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    secondary: String = "",
    destructive: Boolean = false,
    enabled: Boolean = true,
    opens: Boolean = false,
    check: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val ink = when {
        !enabled -> Surface.meta
        destructive -> StateColor.Red.text
        else -> Surface.ink
    }
    KitMenuItem(
        text = {
            Column(Modifier.padding(vertical = 4.dp)) {
                Text(label, color = ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (secondary.isNotEmpty()) KitText(secondary, KitType.Meta, Surface.meta, maxLines = 2)
            }
        },
        leadingIcon = check ?: if (icon.isEmpty()) null else ({ CentraidIcon(icon, tint = ink, size = KIT_MENU_LEAD) }),
        trailingIcon = if (opens) ({ CentraidIcon("ChevronRight", tint = Surface.meta, size = 16.dp) }) else trailing,
        enabled = enabled,
        onClick = onClick,
        modifier = modifier,
    )
}

/** Sets one group of a menu apart from the next. */
@Composable
internal fun KitMenuDivider() {
    Spacer(Modifier.fillMaxWidth().padding(vertical = 4.dp).height(KitGeometry.HAIRLINE).background(Surface.border))
}
