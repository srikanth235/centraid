package dev.centraid.android.session

import android.Manifest
import android.os.Build
import centraid.core.v1.FollowGrant
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class StorePermissionStatusTest {
    @Test
    fun grantedStoreReadsRemainGrantedWithoutAnActivity() {
        val context = RuntimeEnvironment.getApplication()
        shadowOf(context).grantPermissions(Manifest.permission.READ_CONTACTS, Manifest.permission.READ_CALENDAR)

        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, existingStoreGrant(context, "contacts"))
        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, existingStoreGrant(context, "calendar"))
    }

    @Test
    fun selectedPhotosAreReportedAsLimitedWithoutAnActivity() {
        if (Build.VERSION.SDK_INT < 34) return
        val context = RuntimeEnvironment.getApplication()
        shadowOf(context).grantPermissions(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)

        assertEquals(FollowGrant.FOLLOW_GRANT_LIMITED, existingStoreGrant(context, "camera_roll"))
    }
}
