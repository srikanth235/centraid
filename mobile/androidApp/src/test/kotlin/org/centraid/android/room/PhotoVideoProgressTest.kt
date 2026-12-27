package org.centraid.android.room

import org.centraid.android.kit.mediaProgress
import org.junit.Assert.assertEquals
import org.junit.Test

class PhotoVideoProgressTest {
    @Test
    fun theScrubberStaysInsideTheTrack() {
        assertEquals(0f, mediaProgress(10, 0), 0f)
        assertEquals(25f / 60f, mediaProgress(25_000, 60_000), 0.0001f)
        assertEquals(1f, mediaProgress(70_000, 60_000), 0f)
        assertEquals(0f, mediaProgress(-5, 60_000), 0f)
    }
}
