package org.centraid.android.session

import android.Manifest.permission.ACCESS_BACKGROUND_LOCATION
import android.Manifest.permission.ACCESS_COARSE_LOCATION
import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.annotation.SuppressLint
import android.content.Context
import android.location.Location
import android.location.LocationManager
import android.location.LocationRequest
import android.os.Build
import android.os.CancellationSignal
import android.os.SystemClock
import androidx.core.content.ContextCompat
import androidx.core.location.LocationManagerCompat
import androidx.core.util.Consumer
import centraid.core.v1.FollowGrant
import centraid.core.v1.ShellCurrentLocation
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellGrant
import centraid.core.v1.ShellPosition
import kotlin.coroutines.resume
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import org.centraid.android.kit.EffectReason
import org.centraid.android.notify.NotifyStore

private const val MAX_FIX_AGE_MS = 60_000L
internal const val FIX_TIMEOUT_MS = 8_000L
private const val PRECISE_TIMEOUT_MS = 20_000L

internal fun Context.locationGrant(): FollowGrant {
    val manager = getSystemService(LocationManager::class.java)
    return when {
        manager == null || !LocationManagerCompat.isLocationEnabled(manager) -> FollowGrant.FOLLOW_GRANT_UNAVAILABLE
        has(ACCESS_COARSE_LOCATION) -> FollowGrant.FOLLOW_GRANT_GRANTED
        else -> FollowGrant.FOLLOW_GRANT_REFUSED
    }
}

@OptIn(ExperimentalCoroutinesApi::class)
internal suspend fun currentLocation(
    context: Context,
    request: ShellCurrentLocation,
    resumed: StateFlow<Boolean>,
    openSettings: suspend () -> Unit = {},
    ask: suspend (List<String>) -> Boolean?,
): ShellEffectResult {
    fun grant(value: FollowGrant) = ShellEffectResult(grant = ShellGrant(grant = value))
    fun noWindow() = ShellEffectResult(failed = ShellFailed(reason = EffectReason.NO_WINDOW))

    // The system's own question answers a moment before the app is in front again.
    if (request.precise) withTimeoutOrNull(FIX_TIMEOUT_MS) { resumed.first { it } }
    if (!resumed.value) return noWindow()
    val before = context.locationGrant()
    if (request.ask_permission) {
        val asked = when {
            before == FollowGrant.FOLLOW_GRANT_UNAVAILABLE -> true
            request.precise -> context.askForPlaces(request.always, openSettings, ask)
            before == FollowGrant.FOLLOW_GRANT_GRANTED -> true
            else -> ask(listOf(ACCESS_COARSE_LOCATION))
        }
        return if (asked == null) noWindow() else grant(context.locationGrant())
    }
    if (before != FollowGrant.FOLLOW_GRANT_GRANTED) return grant(before)
    val fix = withTimeoutOrNull(if (request.precise) PRECISE_TIMEOUT_MS else FIX_TIMEOUT_MS) {
        resumed.mapLatest { active -> if (active) context.oneFix(request.precise) else null }.first()
    }
    if (!resumed.value) return noWindow()
    val after = context.locationGrant()
    if (after != FollowGrant.FOLLOW_GRANT_GRANTED) return grant(after)
    val position = fix?.currentPosition()
        ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    return ShellEffectResult(position = position)
}

/** Null when there was no window to ask in. "Always" is asked by itself, as Android 11 and later need. */
private suspend fun Context.askForPlaces(
    always: Boolean,
    openSettings: suspend () -> Unit,
    ask: suspend (List<String>) -> Boolean?,
): Boolean? {
    val store = NotifyStore(this)
    if (!has(ACCESS_FINE_LOCATION)) {
        val allowed = ask(listOf(ACCESS_FINE_LOCATION, ACCESS_COARSE_LOCATION)) ?: return null
        store.markPlaceAsked()
        if (!allowed) return false
    }
    if (!always || Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return true
    if (!has(ACCESS_FINE_LOCATION) || has(ACCESS_BACKGROUND_LOCATION)) return true
    // The system stops answering a question it has been refused, so the second time is its own page.
    if (store.alwaysAsked()) {
        openSettings()
        return true
    }
    val allowed = ask(listOf(ACCESS_BACKGROUND_LOCATION)) ?: return null
    store.markAlwaysAsked()
    return allowed
}

@SuppressLint("MissingPermission")
internal suspend fun Context.oneFix(precise: Boolean): Location? {
    val manager = getSystemService(LocationManager::class.java) ?: return null
    return try {
        val provider = when {
            Build.VERSION.SDK_INT >= 31 && manager.isProviderEnabled(LocationManager.FUSED_PROVIDER) ->
                LocationManager.FUSED_PROVIDER
            precise && has(ACCESS_FINE_LOCATION) && manager.isProviderEnabled(LocationManager.GPS_PROVIDER) ->
                LocationManager.GPS_PROVIDER
            manager.isProviderEnabled(LocationManager.NETWORK_PROVIDER) -> LocationManager.NETWORK_PROVIDER
            else -> return null
        }
        suspendCancellableCoroutine { continuation ->
            val signal = CancellationSignal()
            val main = ContextCompat.getMainExecutor(this)
            if (precise && Build.VERSION.SDK_INT >= 31) {
                val best = LocationRequest.Builder(0)
                    .setQuality(LocationRequest.QUALITY_HIGH_ACCURACY)
                    .setDurationMillis(PRECISE_TIMEOUT_MS)
                    .build()
                manager.getCurrentLocation(provider, best, signal, main) { continuation.resume(it) }
            } else {
                LocationManagerCompat.getCurrentLocation(manager, provider, signal, main, Consumer { continuation.resume(it) })
            }
            continuation.invokeOnCancellation { signal.cancel() }
        }
    } catch (_: SecurityException) {
        null
    } catch (_: IllegalArgumentException) {
        null
    }
}

internal fun Location.currentPosition(): ShellPosition? {
    val now = System.currentTimeMillis()
    val elapsed = SystemClock.elapsedRealtimeNanos()
    if (time !in (now - MAX_FIX_AGE_MS)..now) return null
    if (elapsedRealtimeNanos !in (elapsed - MAX_FIX_AGE_MS * 1_000_000)..elapsed) return null
    if (latitude !in -90.0..90.0 || longitude !in -180.0..180.0) return null
    if (!hasAccuracy() || !accuracy.isFinite() || accuracy < 0f) return null
    return ShellPosition(
        latitude = latitude,
        longitude = longitude,
        accuracy_m = accuracy.toDouble(),
        measured_at_ms = time,
    )
}
