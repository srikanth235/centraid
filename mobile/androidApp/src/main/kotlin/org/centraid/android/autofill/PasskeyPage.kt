package org.centraid.android.autofill

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Base64
import androidx.annotation.RequiresApi
import androidx.credentials.CreatePasswordRequest
import androidx.credentials.CreatePasswordResponse
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPasswordOption
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PasswordCredential
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.domerrors.InvalidStateError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.provider.CallingAppInfo
import androidx.credentials.provider.PendingIntentHandler
import centraid.core.v1.LockerFillAsk
import centraid.core.v1.LockerFillBox
import centraid.core.v1.LockerFillBrowsers
import centraid.core.v1.LockerFillPlace
import centraid.core.v1.LockerFillRequest
import centraid.core.v1.LockerPasskeyClient
import centraid.core.v1.LockerSaveAsk
import centraid.core.v1.ShellFillAnswer
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.centraid.android.session.AppSession

/** An ask from Android's credential manager, which has passkeys and, for apps, passwords too. */
@RequiresApi(PasskeyPage.FIRST_SDK)
internal class PasskeyPage private constructor(private val page: Activity) {
    /** What the member asked for. Null when the caller is not the site it asks a passkey for. */
    suspend fun request(open: AppSession.Open): LockerFillRequest? {
        val browsers = browsersOf(open)
        PendingIntentHandler.retrieveProviderCreateCredentialRequest(page.intent)?.let { asked ->
            val app = asked.callingAppInfo
            return when (val making = asked.callingRequest) {
                is CreatePublicKeyCredentialRequest -> {
                    val json = making.requestJson
                    clientOf(page, app, browsers, json, making.clientDataHash, creating = true)
                        ?.let { LockerFillRequest(passkey_new = PasskeyJson.new(json, it)) }
                }
                is CreatePasswordRequest -> LockerFillRequest(
                    save = LockerSaveAsk(place = place(app, browsers), username = making.id, password = making.password),
                )
                else -> null
            }
        }
        val asked = PendingIntentHandler.retrieveProviderGetCredentialRequest(page.intent) ?: return null
        val password = asked.credentialOptions.any { it is GetPasswordOption }
        val passkey = asked.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().firstOrNull()
        if (passkey != null) {
            val json = passkey.requestJson
            return clientOf(page, asked.callingAppInfo, browsers, json, passkey.clientDataHash, creating = false)
                ?.let { LockerFillRequest(passkey_use = PasskeyJson.use(json, it, password)) }
        }
        val boxes = listOf(LockerFillBox.LOCKER_FILL_BOX_USERNAME, LockerFillBox.LOCKER_FILL_BOX_PASSWORD)
        return LockerFillRequest(fill = LockerFillAsk(place = place(asked.callingAppInfo, browsers), boxes = boxes))
            .takeIf { password }
    }

    private fun place(app: CallingAppInfo, browsers: String): LockerFillPlace =
        placeOf(page, app.packageName, originOf(app, browsers).orEmpty())

    /** The answer as Android takes it, or null when there is none to give. */
    fun answer(answer: ShellFillAnswer): Intent? {
        val result = Intent()
        val credential = answer.passkey_signed?.let { PublicKeyCredential(PasskeyJson.signed(it)) }
            ?: answer.login?.let { PasswordCredential(it.username, it.password) }
        when {
            credential != null -> PendingIntentHandler.setGetCredentialResponse(result, GetCredentialResponse(credential))
            answer.passkey_made != null -> PendingIntentHandler.setCreateCredentialResponse(
                result, CreatePublicKeyCredentialResponse(PasskeyJson.made(answer.passkey_made!!)),
            )
            answer.saved != null -> PendingIntentHandler.setCreateCredentialResponse(result, CreatePasswordResponse())
            answer.ended?.already_here == true -> PendingIntentHandler.setCreateCredentialException(
                result, CreatePublicKeyCredentialDomException(InvalidStateError()),
            )
            else -> return null
        }
        return result
    }

    companion object {
        const val FIRST_SDK = Build.VERSION_CODES.UPSIDE_DOWN_CAKE
        const val EXTRA = "org.centraid.android.autofill.PASSKEYS"

        fun of(page: Activity): PasskeyPage? = if (page.intent.hasExtra(EXTRA)) PasskeyPage(page) else null
    }
}

@RequiresApi(PasskeyPage.FIRST_SDK)
internal suspend fun browsersOf(open: AppSession.Open): String =
    open.askLocker(LockerFillRequest(browsers = LockerFillBrowsers()))?.browsers.orEmpty()

/** The page a browser says is open. Null for any other app, and for a browser Locker does not know. */
@RequiresApi(PasskeyPage.FIRST_SDK)
internal fun originOf(app: CallingAppInfo, browsers: String): String? =
    runCatching { app.getOrigin(browsers)?.removeSuffix("/") }.getOrNull()

/** Who signs in with the passkey, once the phone vouches for it: a known browser, or the site's own app. */
@RequiresApi(PasskeyPage.FIRST_SDK)
internal fun clientOf(
    context: Context,
    app: CallingAppInfo,
    browsers: String,
    request: String,
    hash: ByteArray?,
    creating: Boolean,
): LockerPasskeyClient? {
    val origin = originOf(app, browsers)
    val signed = hash?.toByteString()
    val client = LockerPasskeyClient(
        client_data_hash = signed ?: ByteString.EMPTY,
        challenge = if (signed == null) PasskeyJson.challenge(request) else ByteString.EMPTY,
    )
    if (origin != null) return client.copy(origin = origin)
    if (app.isOriginPopulated()) return null
    val signer = signersOf(app.signingInfo).firstOrNull() ?: return null
    if (!isAppOf(context, app.packageName, PasskeyJson.site(request, creating))) return null
    val key = Base64.encodeToString(signer.toByteArray(), Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
    return client.copy(origin = "android:apk-key-hash:$key", site_checked = true)
}
