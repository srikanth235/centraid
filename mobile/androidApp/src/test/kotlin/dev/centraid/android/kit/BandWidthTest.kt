package dev.centraid.android.kit

import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Test

class BandWidthTest {
    private val minimum = listOf(48.dp, 58.dp, 62.dp, 48.dp)

    @Test
    fun compactPlateReservesTheFullLabelAndTouchTarget() {
        assertEquals(listOf(50.dp, 60.dp, 64.dp, 50.dp), bandWidths(224.dp, minimum))
        assertEquals(minimum, bandWidths(200.dp, minimum))
    }

    @Test
    fun widePlateKeepsEqualTargets() {
        assertEquals(List(4) { 70.dp }, bandWidths(280.dp, minimum))
    }
}
