package org.centraid.android.session

import android.Manifest
import android.content.Context
import android.os.Build
import androidx.core.content.PermissionChecker
import centraid.core.v1.FollowGrant

/** Returns the permission state already held by Android, without depending on an Activity. */
internal fun existingStoreGrant(context: Context, system: String): FollowGrant = when (system) {
    "contacts" -> if (context.has(Manifest.permission.READ_CONTACTS)) {
        FollowGrant.FOLLOW_GRANT_GRANTED
    } else {
        FollowGrant.FOLLOW_GRANT_REFUSED
    }
    "calendar" -> if (context.has(Manifest.permission.READ_CALENDAR)) {
        FollowGrant.FOLLOW_GRANT_GRANTED
    } else {
        FollowGrant.FOLLOW_GRANT_REFUSED
    }
    "camera_roll" -> {
        val full = if (Build.VERSION.SDK_INT >= 33) {
            context.has(Manifest.permission.READ_MEDIA_IMAGES)
        } else {
            context.has(Manifest.permission.READ_EXTERNAL_STORAGE)
        }
        when {
            full -> FollowGrant.FOLLOW_GRANT_GRANTED
            Build.VERSION.SDK_INT >= 34 && context.has(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) ->
                FollowGrant.FOLLOW_GRANT_LIMITED
            else -> FollowGrant.FOLLOW_GRANT_REFUSED
        }
    }
    else -> FollowGrant.FOLLOW_GRANT_UNAVAILABLE
}

/** The stores allowed now. Android cannot tell a refusal from a permission never asked for, so neither is named. */
internal fun allowedStores(grantOf: (String) -> FollowGrant): Map<String, FollowGrant> =
    listOf("contacts", "calendar", "camera_roll").associateWith(grantOf)
        .filterValues { it == FollowGrant.FOLLOW_GRANT_GRANTED || it == FollowGrant.FOLLOW_GRANT_LIMITED }

/** Also false when Android holds the permission but answers reads with nothing, as an app-op set to ignore does. */
internal fun Context.has(permission: String): Boolean =
    PermissionChecker.checkSelfPermission(this, permission) == PermissionChecker.PERMISSION_GRANTED
