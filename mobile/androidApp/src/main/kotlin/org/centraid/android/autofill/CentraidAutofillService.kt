package org.centraid.android.autofill

import android.content.Intent
import android.os.Build
import android.os.CancellationSignal
import android.service.autofill.AutofillService
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.SaveCallback
import android.service.autofill.SaveRequest
import androidx.annotation.RequiresApi
import centraid.core.v1.LockerFillAsk
import centraid.core.v1.LockerFillBox
import centraid.core.v1.LockerFillOffered
import centraid.core.v1.LockerFillRequest
import centraid.core.v1.LockerSaveAsk
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.centraid.android.session.AppSession

/**
 * ANDROID ASKING FOR A LOGIN (#1301). It reads which boxes the page has and whose they are, and the core
 * answers what may be said. Everything else happens on Locker's own page, [FillActivity].
 */
@RequiresApi(Build.VERSION_CODES.O)
public class CentraidAutofillService : AutofillService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    override fun onFillRequest(request: FillRequest, cancellationSignal: CancellationSignal, callback: FillCallback) {
        val structure = request.fillContexts.lastOrNull()?.structure
        val work = scope.launch {
            val page = structure?.let(::loginPage)
            val answer = runCatching { page?.let { offer(it) } }.getOrNull()
            if (!cancellationSignal.isCanceled) callback.onSuccess(answer)
        }
        cancellationSignal.setOnCancelListener { work.cancel() }
    }

    private suspend fun offer(page: LoginPage): FillResponse? {
        if (page.boxes.isEmpty() || page.app == packageName || !hasVault(this)) return null
        val place = placeOf(this, page.app, page.address)
        val boxes = page.boxes.map { it.kind }.distinct()
        val said = AppSession.use(this) {
            it.askLocker(LockerFillRequest(offered = LockerFillOffered(place = place, boxes = boxes)))
        }?.suggestion ?: return null
        val fillable = page.fillable.map { FillBox(it.box.id!!, it.kind) }
        return Suggestions.offer(this, page, said) { all ->
            val ask = LockerFillAsk(place = place, boxes = fillable.map { it.kind }.distinct(), all = all)
            FillActivity.toFill(this, ask, fillable)
        }
    }

    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        val pages = request.fillContexts.map { loginPage(it.structure) }
        val page = pages.lastOrNull { it.typed(LockerFillBox.LOCKER_FILL_BOX_PASSWORD).isNotEmpty() }
        if (page == null) {
            callback.onSuccess()
            return
        }
        val username = pages.filter { it.app == page.app && it.address == page.address }
            .map { it.typed(LockerFillBox.LOCKER_FILL_BOX_USERNAME) }.lastOrNull(String::isNotEmpty)
        val open = FillActivity.toKeep(
            this,
            LockerFillRequest(
                save = LockerSaveAsk(
                    place = placeOf(this, page.app, page.address),
                    username = username.orEmpty(),
                    password = page.typed(LockerFillBox.LOCKER_FILL_BOX_PASSWORD),
                ),
            ),
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            callback.onSuccess(open.intentSender)
        } else {
            callback.onSuccess()
            runCatching { open.send(this, 0, Intent()) }
        }
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }
}
