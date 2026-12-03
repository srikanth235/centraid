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
}
