package dev.centraid.android.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.centraid.android.theme.centraidDark
import dev.centraid.design.CentraidCatalog
import dev.centraid.design.CentraidGeometry

@Composable
public fun AppMark(
    appId: String,
    modifier: Modifier = Modifier,
    size: Dp = 32.dp,
    muted: Boolean = false,
    mutedBackground: Color = Color.Transparent,
    mutedInk: Color = Color.Transparent,
    filled: Boolean = false,
    radius: Dp? = null,
) {
    val app = appId
    val accent = appAccent(app)
    val dark = centraidDark()
    val iconKey = CentraidCatalog.byId[app]?.iconKey ?: return
    val iconSize = size.value.times(0.55f).toInt().coerceIn(14, 16).dp
    Box(
        modifier = modifier
            .size(size)
            .background(
                color = when {
                    muted -> mutedBackground
                    filled -> accent.fill
                    else -> accent.tint ?: accent.wash(dark)
                },
                shape = RoundedCornerShape(
                    radius ?: (size.value * CentraidGeometry.ICON_CHIP_RADIUS_RATIO).toFloat().dp,
                ),
            ),
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(
            iconKey = iconKey,
            tint = when {
                muted -> mutedInk
                filled -> accent.onFill
                else -> accent.text
            },
            size = iconSize,
        )
    }
}
