package dev.centraid.android.kit

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import dev.centraid.design.CentraidScale

/** The menu row's height: the 44 of the boards inside Android's 48 dp hit area. */
internal val KIT_MENU_ROW = 48.dp

/** The check column's width, drawn only in a section that holds a choice. */
internal val KIT_MENU_CHECK = 16.dp

/**
 * THE KIT MENU (`FilterMenu.dc.html`, behaviour.md): every Android menu (the funnel, "…", a row's
 * long-press) on the card radius and the card's soft surface with a hairline and a low shadow, rather than
 * Material's near-square, hard-shadowed menu. It opens under its anchor, so it never covers the title,
 * and it dims the page behind it as the boards do ([MenuScrim]).
 */
@Composable
internal fun KitMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    containerColor: Color = Surface.card,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (expanded) MenuScrim(onDismissRequest)
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier.widthIn(min = 200.dp, max = 280.dp),
        offset = DpOffset(0.dp, 6.dp),
        shape = RoundedCornerShape(CentraidScale.cardRadius.dp),
        containerColor = containerColor,
        tonalElevation = 0.dp,
        shadowElevation = 4.dp,
        border = BorderStroke(KitGeometry.HAIRLINE, Surface.border),
        content = content,
    )
}

private object WindowOrigin : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset = IntOffset.Zero
}

@Composable
private fun MenuScrim(onDismissRequest: () -> Unit) {
    val scrim = sheetScrim
    Popup(popupPositionProvider = WindowOrigin, properties = PopupProperties(clippingEnabled = false)) {
        Box(
            Modifier
                .fillMaxSize()
                .background(scrim)
                .clickable(interactionSource = null, indication = null, onClick = onDismissRequest),
        )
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
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        CompositionLocalProvider(LocalContentColor provides if (enabled) Surface.ink else Surface.meta) {
            ProvideTextStyle(kitTextStyle(KitType.Row)) {
                leadingIcon?.let { Box(Modifier.size(KIT_MENU_CHECK), contentAlignment = Alignment.Center) { it() } }
                Box(Modifier.weight(1f)) { text() }
                trailingIcon?.invoke()
            }
        }
    }
}

/** The check column's mark: a tick when `checked`, the column's empty width otherwise. */
@Composable
internal fun KitMenuCheck(checked: Boolean) {
    if (checked) CentraidIcon("Check", tint = Surface.ink, size = KIT_MENU_CHECK) else Spacer(Modifier.size(KIT_MENU_CHECK))
}
