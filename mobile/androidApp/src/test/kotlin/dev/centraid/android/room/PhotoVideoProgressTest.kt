package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Test

class PhotoVideoProgressTest {
    @Test
    fun theScrubberStaysInsideTheTrack() {
        assertEquals(0f, videoProgress(10, 0), 0f)
        assertEquals(25f / 60f, videoProgress(25_000, 60_000), 0.0001f)
        assertEquals(1f, videoProgress(70_000, 60_000), 0f)
        assertEquals(0f, videoProgress(-5, 60_000), 0f)
    }
}
