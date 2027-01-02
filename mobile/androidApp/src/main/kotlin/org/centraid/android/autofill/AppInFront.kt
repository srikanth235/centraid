package org.centraid.android.autofill

import android.content.Context
import android.content.pm.PackageManager
import android.content.pm.SigningInfo
import android.content.pm.verify.domain.DomainVerificationManager
import android.content.pm.verify.domain.DomainVerificationUserState
import android.os.Build
import androidx.annotation.RequiresApi
import centraid.core.v1.LockerFillPlace
import okio.ByteString
import okio.ByteString.Companion.toByteString

/** The app in front as the system knows it: its name and the certificates it is signed by. */
internal fun placeOf(context: Context, app: String, address: String): LockerFillPlace = LockerFillPlace(
    address = address,
    app = app,
    app_name = runCatching {
        val packages = context.packageManager
        packages.getApplicationLabel(packages.getApplicationInfo(app, 0)).toString()
    }.getOrDefault(""),
    signers = signersOf(context, app),
)

/** None when the system cannot tell, and then no login is matched to the app. */
private fun signersOf(context: Context, app: String): List<ByteString> = runCatching {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        context.packageManager.getPackageInfo(app, PackageManager.GET_SIGNING_CERTIFICATES).signingInfo?.let(::signersOf)
    } else {
        @Suppress("DEPRECATION", "PackageManagerGetSignatures")
        context.packageManager.getPackageInfo(app, PackageManager.GET_SIGNATURES).signatures
            ?.singleOrNull()?.let { listOf(it.toByteArray().toByteString().sha256()) }
    }
}.getOrNull().orEmpty()

/** The one in use first. An app signed by several at once has no single certificate to be known by. */
@RequiresApi(Build.VERSION_CODES.P)
internal fun signersOf(signing: SigningInfo): List<ByteString> =
    if (signing.hasMultipleSigners()) emptyList()
    else signing.signingCertificateHistory.orEmpty().map { it.toByteArray().toByteString().sha256() }.asReversed()

/** Whether the phone itself checked that [site] calls [app] its own. */
internal fun isAppOf(context: Context, app: String, site: String): Boolean {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return false
    val links = context.getSystemService(DomainVerificationManager::class.java) ?: return false
    val state = runCatching { links.getDomainVerificationUserState(app) }.getOrNull() ?: return false
    return state.hostToStateMap[site] == DomainVerificationUserState.DOMAIN_STATE_VERIFIED
}
