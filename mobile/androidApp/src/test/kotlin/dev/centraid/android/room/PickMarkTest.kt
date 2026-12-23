package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Test

class PickMarkTest {
    @Test
    fun aPhotoAlreadyInTheAlbumIsFadedWhateverElseIsTrue() {
        assertEquals(PickMark.Existing, pickMark(selecting = true, selected = true, existing = true))
        assertEquals(PickMark.Existing, pickMark(selecting = true, selected = false, existing = true))
    }

    @Test
    fun aPickedPhotoIsChosenAndAFreeOneIsAnOpenRing() {
        assertEquals(PickMark.Chosen, pickMark(selecting = true, selected = true, existing = false))
        assertEquals(PickMark.Open, pickMark(selecting = true, selected = false, existing = false))
    }

    @Test
    fun nothingIsMarkedUntilTheMemberSelects() {
        assertEquals(PickMark.None, pickMark(selecting = false, selected = true, existing = false))
    }
}
