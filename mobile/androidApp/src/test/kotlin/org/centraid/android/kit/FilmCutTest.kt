package org.centraid.android.kit

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FilmCutTest {
    @Test fun aCopyEndsWhereNoKeptFrameNeedsALaterOne() {
        val plain = listOf(0L, 33, 66, 100, 133, 166, 200)
        assertEquals(150L, FilmCut.end(plain, 150))
        assertEquals(100L, FilmCut.end(plain, 100))
        val mixed = listOf(0L, 100, 33, 66, 200, 133, 166)
        assertEquals(133L, FilmCut.end(mixed, 180))
        assertEquals(210L, FilmCut.end(mixed, 210))
        assertNull(FilmCut.end(listOf(0L, 400, 100, 200, 300), 250))
    }

    @Test fun theSoundEndsBeforeAnyPacketThatTellsOfTheTimeAfter() {
        val packets = (0L..200 step 20).toList()
        assertEquals(80L, FilmCut.soundEnd(packets, 110))
        assertEquals(80L, FilmCut.soundEnd(packets, 119))
        assertEquals(100L, FilmCut.soundEnd(packets, 120 + 19))
        assertEquals(400L, FilmCut.soundEnd(packets, 400))
    }
}
