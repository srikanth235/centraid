package dev.centraid.android.kit

import android.view.WindowManager
import androidx.activity.ComponentActivity
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class ScreenshotShieldLeaseTest {
    @Test
    fun disposingHostReleasesOnlyItsCountedWindowHold() {
        val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        val window = activity.window
        val host = ScreenshotShieldLease()
        SecureHolds.take(window)

        host.set(on = true, window = window)
        assertTrue(window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
        host.release()
        assertTrue("the secure Room still owns its independent hold", window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)

        SecureHolds.release(window)
        assertFalse(window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
    }
}
