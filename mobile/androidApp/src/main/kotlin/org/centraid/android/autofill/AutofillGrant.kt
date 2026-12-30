package org.centraid.android.autofill

import android.content.ComponentName
import android.content.Context
import android.credentials.CredentialManager
import android.os.Build
import android.view.autofill.AutofillManager
import centraid.core.v1.FollowGrant

/** Whether Android fills from here: with passkeys, without them, not yet, or never on this phone. */
internal fun autofillGrant(context: Context): FollowGrant {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return FollowGrant.FOLLOW_GRANT_UNAVAILABLE
    val autofill = context.getSystemService(AutofillManager::class.java)
    if (autofill?.isAutofillSupported != true) return FollowGrant.FOLLOW_GRANT_UNAVAILABLE
    if (!autofill.hasEnabledAutofillServices()) return FollowGrant.FOLLOW_GRANT_REFUSED
    val passkeys = Build.VERSION.SDK_INT >= PasskeyPage.FIRST_SDK && runCatching {
        context.getSystemService(CredentialManager::class.java)
            ?.isEnabledCredentialProviderService(ComponentName(context, CentraidCredentialService::class.java))
    }.getOrNull() == true
    return if (passkeys) FollowGrant.FOLLOW_GRANT_GRANTED else FollowGrant.FOLLOW_GRANT_LIMITED
}
