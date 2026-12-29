package org.centraid.android.kit

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.HoverInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawOutline
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.semantics.Role
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

@Composable
internal fun filledHighlight(): PressHighlight =
    PressHighlight(appAccent("").onFill.copy(alpha = 0.12f), LocalReducedMotion.current)

@Composable
internal fun rememberInsetPress(): InsetPress = remember { InsetPress() }

internal class InsetPress {
    private val source = MutableInteractionSource()

    fun button(enabled: Boolean = true, role: Role = Role.Button, onClick: () -> Unit): Modifier =
        Modifier.clickable(interactionSource = source, indication = null, enabled = enabled, role = role, onClick = onClick)

    fun toggle(checked: Boolean, role: Role, enabled: Boolean = true, onChange: (Boolean) -> Unit): Modifier =
        Modifier.toggleable(value = checked, interactionSource = source, indication = null, enabled = enabled, role = role, onValueChange = onChange)

    fun radio(selected: Boolean, onClick: () -> Unit): Modifier =
        Modifier.selectable(selected = selected, interactionSource = source, indication = null, role = Role.RadioButton, onClick = onClick)

    @Composable
    fun face(shape: Shape = CircleShape, filled: Boolean = false): Modifier =
        Modifier.clip(shape).indication(source, if (filled) filledHighlight() else LocalIndication.current)
}

/** Filled controls share the default text colour, so shade them with the contrasting ink. */
@Composable
internal fun Modifier.filledClickable(
    enabled: Boolean,
    filled: Boolean = true,
    role: Role? = null,
    onClick: () -> Unit,
): Modifier = if (filled) {
    clickable(
        interactionSource = null,
        indication = filledHighlight(),
        enabled = enabled,
        role = role,
        onClick = onClick,
    )
} else {
    clickable(enabled = enabled, role = role, onClick = onClick)
}

/**
 * A control can leave the screen before a ripple reaches the opposite edge.
 * Tint the complete target on the first frame. Only the release fades.
 */
internal data class PressHighlight(
    val ink: Color,
    val reducedMotion: Boolean = false,
    val ground: Shape? = null,
) : IndicationNodeFactory {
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
                                    if (reducedMotion) {
                                        // A quick tap may deliver Press and Release in the same frame.
                                        withFrameNanos { }
                                        press = 0f
                                    } else {
                                        animate(press, 0f, animationSpec = tween(120)) { value, _ -> press = value }
                                    }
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

            override fun onDetach() = clear()
            override fun onReset() = clear()

            private fun clear() {
                release?.cancel()
                press = 0f
                focused = false
                hovered = false
            }

            override fun ContentDrawScope.draw() {
                val level = if (focused || hovered) 1f else press
                if (level > 0f && ground != null) {
                    drawOutline(ground.createOutline(size, layoutDirection, this), ink, alpha = level)
                }
                drawContent()
                if (level > 0f && ground == null) drawRect(ink, alpha = level)
            }
        }
}
