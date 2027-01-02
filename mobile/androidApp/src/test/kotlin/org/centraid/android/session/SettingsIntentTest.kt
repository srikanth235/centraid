package org.centraid.android.session

import android.provider.Settings
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SettingsIntentTest {
    @Test
    fun screenLockOpensSecuritySettingsWithoutTargetingAnApp() {
        val intent = settingsIntent("screen_lock", app)
        assertEquals(Settings.ACTION_SECURITY_SETTINGS, intent.action)
        assertEquals(null, intent.data)
    }

    private val app = "org.centraid.example"

    @Test
    fun exactTimingOpensThisAppsAlarmPermission() {
        val intent = settingsIntent("exact_alarms", app)
        assertEquals(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, intent.action)
        assertEquals("package:$app", intent.dataString)
    }

    @Test
    fun notificationDenialStillOpensThisAppsNotificationSettings() {
        val intent = settingsIntent("notifications", app)
        assertEquals(Settings.ACTION_APP_NOTIFICATION_SETTINGS, intent.action)
        assertEquals(app, intent.getStringExtra(Settings.EXTRA_APP_PACKAGE))
    }

    @Test
    fun locationServicesAndAppPermissionUseSeparateSettings() {
        val location = settingsIntent("location_services", app)
        assertEquals(Settings.ACTION_LOCATION_SOURCE_SETTINGS, location.action)
        assertEquals(null, location.data)
        val permission = settingsIntent("location", app)
        assertEquals(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, permission.action)
        assertEquals("package:$app", permission.dataString)
    }

    @Test
    fun otherStoresKeepAppDetails() {
        val intent = settingsIntent("contacts", app)
        assertEquals(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, intent.action)
        assertEquals("package:$app", intent.dataString)
    }
}
