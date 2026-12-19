package dev.centraid.android.session

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.ResolveInfo
import androidx.health.connect.client.PermissionController
import androidx.health.connect.client.permission.HealthPermission
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

private fun context(): Context = ApplicationProvider.getApplicationContext()

private fun screen() = ResolveInfo().apply {
    activityInfo = ActivityInfo().apply { packageName = "provider"; name = "Screen" }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HealthPermissionScreenFrameworkTest {
    @Test
    fun theFrameworkRequestIsTheScreenOnAndroid14AndLater() {
        val context = context()
        assertFalse(HealthFollowReader.permissionScreenExists(context))
        shadowOf(context.packageManager).addResolveInfoForIntent(Intent(HealthFollowReader.FRAMEWORK_REQUEST_PERMISSIONS), screen())
        assertTrue(HealthFollowReader.permissionScreenExists(context))
    }

    @Test
    fun theContractsOwnIntentIsHandledInProcessAndProvesNothing() {
        val context = context()
        val intent = PermissionController.createRequestPermissionResultContract()
            .createIntent(context, setOf(HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND))
        shadowOf(context.packageManager).addResolveInfoForIntent(intent, screen())
        assertFalse(HealthFollowReader.permissionScreenExists(context))
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class HealthPermissionScreenProviderTest {
    @Test
    fun theProvidersScreenIsWhatBelowAndroid14Resolves() {
        val context = context()
        assertFalse(HealthFollowReader.permissionScreenExists(context))
        val intent = PermissionController.createRequestPermissionResultContract()
            .createIntent(context, setOf(HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND))
        shadowOf(context.packageManager).addResolveInfoForIntent(intent, screen())
        assertTrue(HealthFollowReader.permissionScreenExists(context))
    }
}
