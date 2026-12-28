package org.centraid.android.session

import android.Manifest
import android.app.AppOpsManager
import android.os.Build
import android.os.Process
import centraid.core.v1.FollowGrant
import centraid.core.v1.FollowRequest
import centraid.core.v1.FollowResponse
import centraid.core.v1.FollowStatus
import centraid.core.v1.FollowVerb
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellStoreRead
import kotlinx.coroutines.runBlocking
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
    fun checkTheExactPendingReadBeforeAndAfterASystemDialog() = runBlocking {
        val pending = FollowStatus(asking = true)
        for (name in listOf("contacts", "calendar", "camera_roll", "health", "files")) {
            val effect = ShellEffect(effect_id = 51L, store_read = ShellStoreRead(system = name, ask_permission = true))
            assertEquals(true, effect.isCurrentRead { request ->
                assertEquals(FollowVerb.FOLLOW_VERB_STATUS, request.verb)
                assertEquals(name, request.system)
                assertEquals(51L, request.ask_id)
                FollowResponse(status = pending)
            })
            // A new request for the same store may be pending after a vault switch.
            assertEquals(false, effect.isCurrentRead { FollowResponse(status = pending, stale = true) })
            assertEquals(false, effect.isCurrentRead { FollowResponse(status = pending, declined = true) })
            assertEquals(false, effect.isCurrentRead { FollowResponse(status = FollowStatus(asking = false)) })
            assertEquals(false, effect.isCurrentRead { FollowResponse() })
            assertEquals(false, effect.isCurrentRead { null })
            assertEquals(false, effect.copy(effect_id = 0L).isCurrentRead { error("ordinary status must not authorize a read") })
        }
    }

    @Test
    fun imagesOrVideoAloneAreLimitedAndCannotProveADisappearance() {
        val images = Manifest.permission.READ_MEDIA_IMAGES
        val video = Manifest.permission.READ_MEDIA_VIDEO
        assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, mediaGrant(emptySet()))
        assertEquals(FollowGrant.FOLLOW_GRANT_LIMITED, mediaGrant(setOf(images)))
        assertEquals(FollowGrant.FOLLOW_GRANT_LIMITED, mediaGrant(setOf(video)))
        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, mediaGrant(setOf(images, video)))
    }

    @Test
    fun losingAccessDuringAReadRetiresThePayloadAndPreservesTheAskId() {
        for (store in listOf("contacts", "calendar", "camera_roll", "health")) {
            val original = FollowRequest(
                system = store, ask_id = 41L, grant = FollowGrant.FOLLOW_GRANT_GRANTED,
                input_json = """{"complete":true,"records":[{"id":"before"}]}""",
            )
            assertEquals(original, original.checkedAgainst(original.grant))
            val denied = original.checkedAgainst(FollowGrant.FOLLOW_GRANT_REFUSED)
            assertEquals(41L, denied.ask_id)
            assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, denied.grant)
            assertEquals("", denied.input_json)
            val narrowed = original.checkedAgainst(FollowGrant.FOLLOW_GRANT_LIMITED)
            assertEquals(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, narrowed.grant)
            assertEquals("", narrowed.input_json)
        }
    }

    @Test
    fun twoLimitedGrantsCanAllowDifferentData() {
        for (store in listOf("health", "camera_roll")) {
            val reply = FollowRequest(
                system = store, grant = FollowGrant.FOLLOW_GRANT_LIMITED, input_json = "old data",
                refused = listOf("previous"), background_refused = true,
            )
            assertEquals(reply, reply.checkedAgainst(reply.grant))
            val lost = reply.checkedAgainst(reply.grant, lostPermission = true)
            assertEquals(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, lost.grant)
            assertEquals("", lost.input_json)
            assertEquals(emptyList<String>(), lost.refused)
            assertEquals(false, lost.background_refused)
        }
    }

    @Test
    fun grantedStoreReadsRemainGrantedWithoutAnActivity() {
        val context = RuntimeEnvironment.getApplication()
        shadowOf(context).grantPermissions(Manifest.permission.READ_CONTACTS, Manifest.permission.READ_CALENDAR)

        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, existingStoreGrant(context, "contacts"))
        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, existingStoreGrant(context, "calendar"))
    }

    @Test
    fun permissionStatusAndTheReaderAgreeForBothMediaNames() {
        val context = RuntimeEnvironment.getApplication()
        val app = shadowOf(context)
        val images = Manifest.permission.READ_MEDIA_IMAGES
        val video = Manifest.permission.READ_MEDIA_VIDEO
        fun checkBoth(expected: FollowGrant) {
            assertEquals(expected, existingStoreGrant(context, "photos"))
            assertEquals(expected, existingStoreGrant(context, "camera_roll"))
        }
        checkBoth(FollowGrant.FOLLOW_GRANT_REFUSED)
        app.grantPermissions(video)
        checkBoth(FollowGrant.FOLLOW_GRANT_LIMITED)
        app.grantPermissions(images)
        checkBoth(FollowGrant.FOLLOW_GRANT_GRANTED)
        app.denyPermissions(video)
        checkBoth(FollowGrant.FOLLOW_GRANT_LIMITED)
        assertEquals(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, existingStoreGrant(context, "reminders"))
    }

    @Test
    fun selectedPhotosAreReportedAsLimitedWithoutAnActivity() {
        if (Build.VERSION.SDK_INT < 34) return
        val context = RuntimeEnvironment.getApplication()
        shadowOf(context).grantPermissions(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)

        assertEquals(FollowGrant.FOLLOW_GRANT_LIMITED, existingStoreGrant(context, "camera_roll"))
    }

    @Test
    fun accessAndroidAnswersWithNothingIsNotAllowed() {
        val context = RuntimeEnvironment.getApplication()
        shadowOf(context).grantPermissions(Manifest.permission.READ_CONTACTS, Manifest.permission.READ_MEDIA_IMAGES)
        val ops = shadowOf(context.getSystemService(AppOpsManager::class.java))
        for (permission in listOf(Manifest.permission.READ_CONTACTS, Manifest.permission.READ_MEDIA_IMAGES)) {
            val op = requireNotNull(AppOpsManager.permissionToOp(permission))
            ops.setMode(op, Process.myUid(), context.packageName, AppOpsManager.MODE_IGNORED)
        }

        assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, existingStoreGrant(context, "contacts"))
        assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, existingStoreGrant(context, "camera_roll"))
    }
}
