package dev.centraid.android.kit

import centraid.core.v1.StatusKind
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StatusLineFadeTest {
    @Test
    fun onlyADoneLineFadesAndNotUnderAScreenReader() {
        assertTrue(statusLineFades(StatusKind.STATUS_KIND_DONE, screenReaderOn = false))
        assertFalse(statusLineFades(StatusKind.STATUS_KIND_DONE, screenReaderOn = true))
        assertFalse(statusLineFades(StatusKind.STATUS_KIND_UNSPECIFIED, screenReaderOn = false))
        assertFalse(statusLineFades(StatusKind.STATUS_KIND_UNSPECIFIED, screenReaderOn = true))
    }

    @Test
    fun aSwipeDownOrSidewaysDismissesAndANudgeOrAnUpwardDragDoesNot() {
        assertTrue(statusLineSwipeDismisses(0f, 40f))
        assertTrue(statusLineSwipeDismisses(-70f, 4f))
        assertFalse(statusLineSwipeDismisses(10f, 12f))
        assertFalse(statusLineSwipeDismisses(0f, -60f))
    }
}
