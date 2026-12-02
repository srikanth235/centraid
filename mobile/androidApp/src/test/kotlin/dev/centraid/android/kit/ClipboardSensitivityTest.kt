package dev.centraid.android.kit

import android.content.ClipData
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class ClipboardSensitivityTest {
    @Test
    fun sensitiveMarkerIsPresentOnTheMinimumSupportedClipboardApi() {
        val clip = ClipData.newPlainText("", "secret")
        ClipboardSensitivity.mark(clip)
        assertTrue(clip.description.extras?.getBoolean("android.content.extra.IS_SENSITIVE") == true)
    }
}
