package org.centraid.android.kit

import android.os.Build
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatDictationAvailabilityTest {
    @Test
    fun theMicIsOfferedOnlyWhereTheOnDeviceRecogniserIsGuaranteed() {
        assertTrue(ChatDictation.offersMic(Build.VERSION_CODES.S) { true })
        assertFalse(ChatDictation.offersMic(Build.VERSION_CODES.S) { false })
        assertFalse(ChatDictation.offersMic(Build.VERSION_CODES.R) { error("never asked below Android 12") })
    }
}
