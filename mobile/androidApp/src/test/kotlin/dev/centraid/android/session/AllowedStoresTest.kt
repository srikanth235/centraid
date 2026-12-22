package dev.centraid.android.session

import centraid.core.v1.FollowGrant
import org.junit.Assert.assertEquals
import org.junit.Test

class AllowedStoresTest {
    @Test
    fun onlyStoresAndroidAllowsAreReportedOnReturn() {
        val held = mapOf(
            "contacts" to FollowGrant.FOLLOW_GRANT_GRANTED,
            "calendar" to FollowGrant.FOLLOW_GRANT_REFUSED,
            "camera_roll" to FollowGrant.FOLLOW_GRANT_LIMITED,
        )
        assertEquals(held - "calendar", allowedStores(held::getValue))
    }
}
