package org.centraid.android.session

import android.content.ComponentName
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
class OpenAddressTest {
    @Test
    fun aNumberAndAMailAddressNameNoCalendarEvent() {
        for (address in listOf("tel:+442079460000", "sms:+442079460000", "mailto:ada@example.com", "https://example.com/?uid=1")) {
            assertNull(address, calendarUid(Uri.parse(address)))
        }
        assertEquals("ev-1", calendarUid(Uri.parse("content://com.android.calendar/events?uid=ev-1")))
    }

    @Test
    fun onlyTheKindsOfLinkNoAppOpensAreReported() {
        val packages = RuntimeEnvironment.getApplication().packageManager
        assertEquals(listOf("tel", "sms", "mailto"), closedSchemes(packages))
        val dialler = ComponentName("com.example.dialler", "Dialler")
        shadowOf(packages).addActivityIfNotPresent(dialler)
        shadowOf(packages).addIntentFilterForActivity(
            dialler,
            IntentFilter(Intent.ACTION_VIEW).apply {
                addDataScheme("tel")
                addCategory(Intent.CATEGORY_DEFAULT)
            },
        )
        assertEquals(listOf("sms", "mailto"), closedSchemes(packages))
    }
}
