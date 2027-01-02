package org.centraid.android.room

import android.os.SystemClock
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.delay
import kotlin.math.abs

internal class PhotoWindow(
    private val counts: List<Int>,
    val newer: Int,
    val total: Int,
    private val columns: Int,
) {
    private val prefix = PhotoIndicatorMath.countPrefix(counts)
    val loaded = prefix.last()
    val firstRow = if (columns > 0) newer / columns else 0
    val rowCount = if (columns > 0 && total > 0) (total - 1) / columns + 1 else counts.size

    fun itemFor(target: Int): Int? =
        PhotoIndicatorMath.itemFor(target - newer, counts, prefix)?.plus(firstRow)

    fun before(row: Int): Int = if (columns > 0) {
        (row.toLong() * columns).coerceIn(0, total.toLong()).toInt()
    } else {
        newer + prefix[row.coerceIn(0, counts.size)]
    }

    fun request(first: Int, last: Int, moving: Boolean = false): Int? {
        if (loaded == 0 || loaded >= total) return null
        val start = before(first)
        val end = before(last + 1)
        val lookAhead = if (moving) columns * 3 else 40
        val margin = ((loaded - (end - start)) / 3).coerceIn(0, lookAhead)
        val towardNewer = newer > 0 && start <= newer + margin
        val towardOlder = newer + loaded < total && end >= newer + loaded - margin
        if (!towardNewer && !towardOlder) return null
        return (start + (end - start) / 2).coerceIn(0, total - 1)
    }
}

internal class PhotoMotion {
    @Volatile private var fastUntil = 0L
    @Volatile private var moving = false

    suspend fun track(state: LazyListState) {
        var previous = state.firstVisibleItemIndex
        var previousAt = 0L
        snapshotFlow { state.isScrollInProgress to state.firstVisibleItemIndex }.collect { (active, row) ->
            val now = SystemClock.uptimeMillis()
            moving = active
            if (!active) {
                fastUntil = 0
                previousAt = 0
            } else if (row != previous) {
                if (abs(row - previous) > 1 || (previousAt != 0L && now - previousAt < 72)) {
                    fastUntil = now + 90
                }
                previousAt = now
            }
            previous = row
        }
    }

    suspend fun beforeRead() {
        if (moving) delay(if (SystemClock.uptimeMillis() < fastUntil) 80 else 16)
    }
}
