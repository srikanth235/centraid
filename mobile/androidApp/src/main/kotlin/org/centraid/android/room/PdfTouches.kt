package org.centraid.android.room

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.positionChanged

/** One finger works on the page; a second one gives up what the first began and moves or enlarges the page. */
internal interface PdfTouches {
    fun down(at: Offset)
    fun drag(points: List<Offset>)
    fun up(at: Offset)
    fun lost()
    fun pinch(from: Offset, to: Offset, by: Float) {}
}

private fun PointerInputChange.path(): List<Offset> = historical.map { it.position } + position

private fun apart(one: Offset, other: Offset): Float = (one - other).getDistance()

internal suspend fun PointerInputScope.readTouches(touches: () -> PdfTouches) = awaitEachGesture {
    val first = awaitFirstDown(requireUnconsumed = false)
    first.consume()
    touches().down(first.position)
    var pinching = false
    var working = true
    do {
        val event = awaitPointerEvent()
        val pressed = event.changes.filter { it.pressed }
        if (pressed.size > 1 && !pinching) {
            pinching = true
            if (working) touches().lost()
            working = false
        }
        if (pinching && pressed.size > 1) {
            val (one, other) = pressed
            val was = (one.previousPosition + other.previousPosition) / 2f
            val by = apart(one.position, other.position) / apart(one.previousPosition, other.previousPosition).coerceAtLeast(1f)
            if (one.previousPressed && other.previousPressed) touches().pinch(was, (one.position + other.position) / 2f, by)
        } else if (working) {
            val finger = event.changes.firstOrNull { it.id == first.id }
            when {
                finger == null -> {
                    working = false
                    touches().lost()
                }
                !finger.pressed -> {
                    working = false
                    touches().up(finger.position)
                }
                finger.positionChanged() -> touches().drag(finger.path())
            }
        }
        event.changes.forEach { it.consume() }
    } while (pressed.isNotEmpty())
}
