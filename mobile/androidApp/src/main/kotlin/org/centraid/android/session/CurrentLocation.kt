package org.centraid.android.session

import android.Manifest.permission.ACCESS_COARSE_LOCATION
import android.content.Context
import android.location.Location
import android.location.LocationManager
import android.os.Build
import android.os.CancellationSignal
import android.os.SystemClock
import androidx.core.content.ContextCompat
import androidx.core.location.LocationManagerCompat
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

private const val MAX_FIX_AGE_MS = 60_000L
private const val FIX_TIMEOUT_MS = 8_000L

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
    ask: suspend (String) -> Boolean?,
): ShellEffectResult {
    fun grant(value: FollowGrant) = ShellEffectResult(grant = ShellGrant(grant = value))
    fun noWindow() = ShellEffectResult(failed = ShellFailed(reason = EffectReason.NO_WINDOW))

    if (!resumed.value) return noWindow()
    val before = context.locationGrant()
    if (request.ask_permission && before == FollowGrant.FOLLOW_GRANT_REFUSED) {
        val allowed = ask(ACCESS_COARSE_LOCATION) ?: return noWindow()
        return grant(if (allowed) context.locationGrant() else FollowGrant.FOLLOW_GRANT_REFUSED)
    }
    if (request.ask_permission || before != FollowGrant.FOLLOW_GRANT_GRANTED) return grant(before)
    val fix = withTimeoutOrNull(FIX_TIMEOUT_MS) {
        resumed.mapLatest { active -> if (active) context.oneFix() else null }.first()
    }
    if (!resumed.value) return noWindow()
    val after = context.locationGrant()
    if (after != FollowGrant.FOLLOW_GRANT_GRANTED) return grant(after)
    val position = fix?.currentPosition()
        ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    return ShellEffectResult(position = position)
}

private suspend fun Context.oneFix(): Location? {
    val manager = getSystemService(LocationManager::class.java) ?: return null
    return try {
        val provider = when {
            Build.VERSION.SDK_INT >= 31 && manager.isProviderEnabled(LocationManager.FUSED_PROVIDER) ->
                LocationManager.FUSED_PROVIDER
            manager.isProviderEnabled(LocationManager.NETWORK_PROVIDER) -> LocationManager.NETWORK_PROVIDER
            else -> return null
        }
        suspendCancellableCoroutine { continuation ->
            val signal = CancellationSignal()
            LocationManagerCompat.getCurrentLocation(manager, provider, signal, ContextCompat.getMainExecutor(this)) {
                continuation.resume(it)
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
