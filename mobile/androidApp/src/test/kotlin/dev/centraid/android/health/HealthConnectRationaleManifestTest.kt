package dev.centraid.android.health

import android.content.Intent
import android.content.pm.PackageManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HealthConnectRationaleManifestTest {
    @Test
    fun declaredHealthReadsHaveBothRequiredRationaleEntrypoints() {
        val context = RuntimeEnvironment.getApplication()
        val packageManager = context.packageManager
        val rationale = packageManager.resolveActivity(
            Intent("androidx.health.ACTION_SHOW_PERMISSIONS_RATIONALE").setPackage(context.packageName),
            PackageManager.MATCH_DEFAULT_ONLY,
        )
        val usage = packageManager.resolveActivity(
            Intent("android.intent.action.VIEW_PERMISSION_USAGE")
                .addCategory("android.intent.category.HEALTH_PERMISSIONS")
                .setPackage(context.packageName),
            PackageManager.MATCH_DEFAULT_ONLY,
        )
        assertNotNull(rationale)
        assertNotNull(usage)
        assertEquals(
            "dev.centraid.android.health.HealthConnectRationaleActivity",
            rationale?.activityInfo?.name,
        )
        assertEquals(
            "dev.centraid.android.health.HealthConnectViewPermissionUsage",
            usage?.activityInfo?.name,
        )
    }
}
