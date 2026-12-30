package org.centraid.android.session

import android.Manifest
import android.content.Context
import android.os.Build
import androidx.core.content.PermissionChecker
import centraid.core.v1.FollowGrant
import centraid.core.v1.FollowRequest
import centraid.core.v1.FollowResponse
import centraid.core.v1.FollowVerb
import centraid.core.v1.ShellEffect
import org.centraid.android.autofill.autofillGrant
import org.centraid.android.screens.mediaPermissions

/** Returns the permission state already held by Android, without depending on an Activity. */
internal fun existingStoreGrant(context: Context, system: String): FollowGrant {
    val permission = when (system) {
        "photos", "camera_roll" -> return mediaGrant(context.grantedMedia())
        "contacts" -> Manifest.permission.READ_CONTACTS
        "calendar" -> Manifest.permission.READ_CALENDAR
        "location" -> return context.locationGrant()
        "autofill" -> return autofillGrant(context)
        "camera" -> Manifest.permission.CAMERA
        "notifications" -> if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null
        else -> null
    } ?: return FollowGrant.FOLLOW_GRANT_UNAVAILABLE
    return if (context.has(permission)) FollowGrant.FOLLOW_GRANT_GRANTED else FollowGrant.FOLLOW_GRANT_REFUSED
}

internal fun Context.grantedMedia(): Set<String> = mediaPermissions().filterTo(mutableSetOf()) { has(it) }

internal fun mediaGrant(permissions: Set<String>): FollowGrant = when {
    RollDeletions.hasFullAccess(Build.VERSION.SDK_INT, permissions::contains) -> FollowGrant.FOLLOW_GRANT_GRANTED
    permissions.isNotEmpty() -> FollowGrant.FOLLOW_GRANT_LIMITED
    else -> FollowGrant.FOLLOW_GRANT_REFUSED
}

/** A queued effect may belong to a disconnected source or a vault that is no longer open. */
internal suspend fun ShellEffect.isCurrentRead(status: suspend (FollowRequest) -> FollowResponse?): Boolean {
    val read = store_read ?: return false
    if (effect_id == 0L) return false
    val answer = status(
        FollowRequest(verb = FollowVerb.FOLLOW_VERB_STATUS, system = read.system, ask_id = effect_id),
    ) ?: return false
    return !answer.stale && !answer.declined && answer.status?.asking == true
}

/** A narrower grant cannot validate data collected under the previous grant. Never
 * submit that data or interpret it as a complete empty source. */
internal fun FollowRequest.checkedAgainst(current: FollowGrant, lostPermission: Boolean = false): FollowRequest {
    if (!grantAllowsSnapshot(system, grant)) return this
    if (grant == current && !lostPermission) return this
    val status = if (current == FollowGrant.FOLLOW_GRANT_REFUSED) current else FollowGrant.FOLLOW_GRANT_UNAVAILABLE
    return copy(grant = status, input_json = "", refused = emptyList(), background_refused = false)
}

/** The stores allowed now. Android cannot tell a refusal from a permission never asked for, so neither is named. */
internal fun allowedStores(grantOf: (String) -> FollowGrant): Map<String, FollowGrant> =
    listOf("contacts", "calendar", "camera_roll").associateWith(grantOf)
        .filterValues { it == FollowGrant.FOLLOW_GRANT_GRANTED || it == FollowGrant.FOLLOW_GRANT_LIMITED }

/** Also false when Android holds the permission but answers reads with nothing, as an app-op set to ignore does. */
internal fun Context.has(permission: String): Boolean =
    PermissionChecker.checkSelfPermission(this, permission) == PermissionChecker.PERMISSION_GRANTED
