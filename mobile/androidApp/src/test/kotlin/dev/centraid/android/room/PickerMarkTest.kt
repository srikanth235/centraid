package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Test

class PickerMarkTest {
    @Test
    fun aPhotoAlreadyInTheAlbumIsFadedWhateverElseIsTrue() {
        assertEquals(PickerMark.Existing, pickerMark(picker = true, selected = true, existing = true))
        assertEquals(PickerMark.Existing, pickerMark(picker = true, selected = false, existing = true))
    }

    @Test
    fun aPickedPhotoIsChosenAndAFreeOneIsAnOpenRing() {
        assertEquals(PickerMark.Chosen, pickerMark(picker = true, selected = true, existing = false))
        assertEquals(PickerMark.Open, pickerMark(picker = true, selected = false, existing = false))
    }

    @Test
    fun theLibraryGridDrawsNoPickerMarks() {
        assertEquals(PickerMark.None, pickerMark(picker = false, selected = true, existing = false))
    }
}
