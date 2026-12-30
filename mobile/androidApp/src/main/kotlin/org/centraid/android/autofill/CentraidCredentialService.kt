package org.centraid.android.autofill

import android.os.CancellationSignal
import android.os.OutcomeReceiver
import androidx.annotation.RequiresApi
import androidx.credentials.exceptions.ClearCredentialException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.provider.BeginCreateCredentialRequest
import androidx.credentials.provider.BeginCreateCredentialResponse
import androidx.credentials.provider.BeginCreatePasswordCredentialRequest
import androidx.credentials.provider.BeginCreatePublicKeyCredentialRequest
import androidx.credentials.provider.BeginGetCredentialRequest
import androidx.credentials.provider.BeginGetCredentialResponse
import androidx.credentials.provider.BeginGetPasswordOption
import androidx.credentials.provider.BeginGetPublicKeyCredentialOption
import androidx.credentials.provider.CallingAppInfo
import androidx.credentials.provider.CreateEntry
import androidx.credentials.provider.CredentialEntry
import androidx.credentials.provider.CredentialProviderService
import androidx.credentials.provider.PasswordCredentialEntry
import androidx.credentials.provider.ProviderClearCredentialStateRequest
import androidx.credentials.provider.PublicKeyCredentialEntry
import centraid.core.v1.LockerFillBox
import centraid.core.v1.LockerFillOffered
import centraid.core.v1.LockerFillRequest
import centraid.core.v1.LockerFillSuggestion
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.centraid.android.session.AppSession

/**
 * ANDROID'S CREDENTIAL MANAGER ASKING (#1301, Android 14 and later): one line that says "Locker" and the
 * site, for a passkey or for an app's password. Which ones there are is read on [FillActivity], after the
 * owner check.
 */
@RequiresApi(PasskeyPage.FIRST_SDK)
public class CentraidCredentialService : CredentialProviderService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    override fun onBeginGetCredentialRequest(
        request: BeginGetCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginGetCredentialResponse, GetCredentialException>,
    ) {
        val work = scope.launch {
            val entry = runCatching { entry(request) }
            if (cancellationSignal.isCanceled) return@launch
            if (entry.isFailure) callback.onError(GetCredentialUnknownException())
            else callback.onResult(BeginGetCredentialResponse(listOfNotNull(entry.getOrNull())))
        }
        cancellationSignal.setOnCancelListener { work.cancel() }
    }

    private suspend fun entry(request: BeginGetCredentialRequest): CredentialEntry? {
        val app = request.callingAppInfo ?: return null
        val options = request.beginGetCredentialOptions
        val open = FillActivity.forPasskeys(this, GET)
        options.filterIsInstance<BeginGetPublicKeyCredentialOption>().firstOrNull()?.let { option ->
            val said = offered(app) { browsers ->
                clientOf(this, app, browsers, option.requestJson, option.clientDataHash, creating = false)
                    ?.let { PasskeyJson.site(option.requestJson, creating = false) }
            }
            if (said != null) return PublicKeyCredentialEntry(this, said.subtitle, open, option, said.title)
        }
        val option = options.filterIsInstance<BeginGetPasswordOption>().firstOrNull() ?: return null
        return offered(app, passkeySite = null)?.let {
            PasswordCredentialEntry(this, it.subtitle, open, option, it.title)
        }
    }

    override fun onBeginCreateCredentialRequest(
        request: BeginCreateCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginCreateCredentialResponse, CreateCredentialException>,
    ) {
        val work = scope.launch {
            val said = runCatching {
                val app = request.callingAppInfo ?: return@runCatching null
                when (request) {
                    is BeginCreatePublicKeyCredentialRequest -> offered(app) { browsers ->
                        clientOf(this@CentraidCredentialService, app, browsers, request.requestJson, request.clientDataHash, true)
                            ?.let { PasskeyJson.site(request.requestJson, creating = true) }
                    }
                    is BeginCreatePasswordCredentialRequest -> offered(app, passkeySite = null)
                    else -> null
                }
            }
            if (cancellationSignal.isCanceled) return@launch
            val open = FillActivity.forPasskeys(this@CentraidCredentialService, CREATE)
            if (said.isFailure) callback.onError(CreateCredentialUnknownException())
            else callback.onResult(BeginCreateCredentialResponse(listOfNotNull(said.getOrNull()?.let { CreateEntry(it.title, open) })))
        }
        cancellationSignal.setOnCancelListener { work.cancel() }
    }

    /** What may be said, for a passkey when [passkeySite] names its site, and else for a password. */
    private suspend fun offered(app: CallingAppInfo, passkeySite: ((String) -> String?)?): LockerFillSuggestion? {
        if (!hasVault(this) || app.packageName == packageName) return null
        return AppSession.use(this) { open ->
            val browsers = browsersOf(open)
            val asked = if (passkeySite == null) {
                LockerFillOffered(
                    place = placeOf(this, app.packageName, originOf(app, browsers).orEmpty()),
                    boxes = listOf(LockerFillBox.LOCKER_FILL_BOX_PASSWORD),
                )
            } else {
                val site = passkeySite(browsers) ?: return@use null
                LockerFillOffered(place = centraid.core.v1.LockerFillPlace(address = site), passkey = true)
            }
            open.askLocker(LockerFillRequest(offered = asked))?.suggestion
        }
    }

    override fun onClearCredentialStateRequest(
        request: ProviderClearCredentialStateRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<Void?, ClearCredentialException>,
    ): Unit = callback.onResult(null)

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private companion object {
        const val GET = 4
        const val CREATE = 5
    }
}
