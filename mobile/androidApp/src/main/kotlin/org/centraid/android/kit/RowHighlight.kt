package org.centraid.android.kit

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.HoverInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.node.DrawModifierNode
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

internal val LocalRowHighlight = staticCompositionLocalOf { RowHighlight(Color.Black.copy(alpha = 0.1f)) }

/**
 * A row can leave the screen before a ripple reaches the opposite edge.
 * Tint the complete clipped row on the first frame. Only the release fades.
 */
internal data class RowHighlight(val ink: Color) : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): Modifier.Node =
        object : Modifier.Node(), DrawModifierNode {
            private var press by mutableFloatStateOf(0f)
            private var focused by mutableStateOf(false)
            private var hovered by mutableStateOf(false)
            private var release: Job? = null

            override fun onAttach() {
                coroutineScope.launch {
                    interactionSource.interactions.collect { event ->
                        when (event) {
                            is PressInteraction.Press -> {
                                release?.cancel()
                                press = 1f
                            }
                            is PressInteraction.Release -> {
                                release?.cancel()
                                release = launch {
                                    animate(press, 0f, animationSpec = tween(120)) { value, _ -> press = value }
                                }
                            }
                            is PressInteraction.Cancel -> {
                                release?.cancel()
                                press = 0f
                            }
                            is FocusInteraction.Focus -> focused = true
                            is FocusInteraction.Unfocus -> focused = false
                            is HoverInteraction.Enter -> hovered = true
                            is HoverInteraction.Exit -> hovered = false
                        }
                    }
                }
            }

            override fun onReset() {
                release?.cancel()
                press = 0f
                focused = false
                hovered = false
            }

            override fun ContentDrawScope.draw() {
                drawContent()
                val level = if (focused || hovered) 1f else press
                if (level > 0f) drawRect(ink, alpha = level)
            }
        }
}
