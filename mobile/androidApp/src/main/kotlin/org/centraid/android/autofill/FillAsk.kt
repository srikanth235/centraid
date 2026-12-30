package org.centraid.android.autofill

import centraid.core.v1.LockerFillRequest
import centraid.core.v1.LockerFillResponse
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import org.centraid.android.kit.VaultLoading
import org.centraid.android.session.AppSession
import org.centraid.core.CoreOutcome
import android.content.Context
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

/** Ask the core. Null when it answers nothing: there is no vault here, or it did not open. */
internal suspend fun AppSession.Open.askLocker(request: LockerFillRequest): LockerFillResponse? {
    notificationOwner.awaitOwner()
    val outcome = core.call(Envelope(request_id = 0, request = Request(locker_fill = request)))
    return (outcome as? CoreOutcome.Answered)?.value?.response?.locker_fill
}

/** A request from another app never makes a vault. */
internal fun hasVault(context: Context): Boolean = VaultLoading.hasVault(context.filesDir)

/**
 * A login to keep on its way to its page. The password stays in this process: the system holds the page's
 * `PendingIntent`, so that carries only a number. A process that was ended in between keeps nothing.
 */
internal object LoginToKeep {
    private class Held(val number: Int, val request: LockerFillRequest)

    private val numbers = AtomicInteger()
    private val held = AtomicReference<Held?>()

    fun hold(request: LockerFillRequest): Int =
        numbers.incrementAndGet().also { held.set(Held(it, request)) }

    fun take(number: Int): LockerFillRequest? {
        val now = held.get()?.takeIf { it.number == number } ?: return null
        return now.request.takeIf { held.compareAndSet(now, null) }
    }
}
