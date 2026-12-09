package dev.centraid.android.kit

import androidx.compose.runtime.mutableIntStateOf

/**
 * THE MOMENTS ONE PART OF THE SHELL TELLS THE REST (#1273): the owner's check passed, so every mark
 * that opens doors (the lock wall's) steps its rooms out and back. A counter, so a mark composed
 * later does not replay an unlock that is already over.
 */
internal object CourtyardMoments {
    val doors = mutableIntStateOf(0)

    fun doorsOpened() {
        doors.intValue += 1
    }
}
