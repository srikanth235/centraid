package dev.centraid.android.screens.backup

import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/** "Use this phone instead" (#1301): Cancel, a swipe away and Back decline; only Continue confirms. */
class UsePhoneTest {
    @Test
    fun cancelSwipeAndBackNeverSendTheConfirmEvent() {
        val dismissal = UsePhone.declined
        assertNotNull(dismissal.use_phone_cancelled)
        assertNull(dismissal.use_phone_confirmed)
        assertNull(dismissal.use_phone_pressed)
    }

    @Test
    fun onlyContinueConfirms() {
        assertNotNull(UsePhone.confirmed.use_phone_confirmed)
        assertNull(UsePhone.confirmed.use_phone_cancelled)
        assertNotNull(UsePhone.pressed.use_phone_pressed)
        assertNull(UsePhone.pressed.use_phone_confirmed)
    }
}
