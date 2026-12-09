package dev.centraid.android.kit

import org.junit.Test
import org.junit.Assert.assertEquals

class ArcFlagsTest {
    @Test
    fun `packed arc flags are separated and other numbers are kept`() {
        assertEquals("a 5 5 0 0 1 -5 5h -2z", spaceArcFlags("a5 5 0 01-5 5h-2z"))
        assertEquals("M .5 .5a 2 2 0 1 0 4 0 2 2 0 0 1 4 0", spaceArcFlags("M.5.5a2 2 0 104 0 2 2 0 014 0"))
    }
}
