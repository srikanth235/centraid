package org.centraid.android.room

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import org.centraid.android.kit.Surface

internal val LocalWindowGround = androidx.compose.runtime.staticCompositionLocalOf { Color.Unspecified }

@Composable
internal fun roomGround(): Color = if (PhotoViewerChrome.hidden) Color.Black else Surface.page
