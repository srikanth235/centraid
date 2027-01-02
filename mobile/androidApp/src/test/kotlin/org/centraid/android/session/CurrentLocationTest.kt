package org.centraid.android.session

import android.Manifest.permission.ACCESS_BACKGROUND_LOCATION
import android.Manifest.permission.ACCESS_COARSE_LOCATION
import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.app.AppOpsManager
import android.location.Location
import android.location.LocationManager
import android.location.LocationManager.FUSED_PROVIDER
import android.location.LocationManager.NETWORK_PROVIDER
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import centraid.core.v1.FollowGrant
import centraid.core.v1.LocationAccess
import centraid.core.v1.ShellCurrentLocation
import centraid.core.v1.ShellPosition
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.centraid.android.kit.EffectReason
import org.centraid.android.notify.NotifyStore
import org.centraid.android.notify.PlaceWatch
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@OptIn(ExperimentalCoroutinesApi::class)
class CurrentLocationTest {
    private val context get() = RuntimeEnvironment.getApplication()
    private val phone get() = shadowOf(requireNotNull(context.getSystemService(LocationManager::class.java)))
    private val foreground = MutableStateFlow(true)
    private val connect = ShellCurrentLocation(ask_permission = true)

    @Before
    fun enableProviders() {
        phone.setLocationEnabled(true)
        phone.setProviderEnabled(FUSED_PROVIDER, true)
        phone.setProviderEnabled(NETWORK_PROVIDER, true)
        shadowOf(context).denyPermissions(ACCESS_COARSE_LOCATION, ACCESS_FINE_LOCATION, ACCESS_BACKGROUND_LOCATION)
    }

    private fun allow() = shadowOf(context).grantPermissions(ACCESS_COARSE_LOCATION)

    private suspend fun read() = currentLocation(context, ShellCurrentLocation(), foreground) {
        error("A save must never ask for permission")
    }

    private fun fix(provider: String = FUSED_PROVIDER) = Location(provider).apply {
        latitude = 48.85
        longitude = 2.35
        accuracy = 2_000f
        time = System.currentTimeMillis()
        elapsedRealtimeNanos = SystemClock.elapsedRealtimeNanos()
    }

    @Test
    fun connectingAsksForCoarseOnlyAndNeverObtainsAPosition() = runTest {
        val result = currentLocation(context, connect, foreground) { permission ->
            assertEquals(listOf(ACCESS_COARSE_LOCATION), permission)
            allow()
            true
        }
        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, result.grant?.grant)
        assertNull(result.position)
        assertEquals(result, currentLocation(context, connect, foreground) { error("Already granted") })
        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, existingStoreGrant(context, "location"))
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun aPlaceAsksForThePreciseLocationAndThenByItselfForAllTheTime() = runTest {
        fun access() = PlaceWatch.access(context, NotifyStore(context).placeAsked())
        val asked = mutableListOf<List<String>>()
        var pages = 0
        suspend fun ask(always: Boolean) = currentLocation(
            context,
            ShellCurrentLocation(ask_permission = true, precise = true, always = always),
            foreground,
            openSettings = { pages += 1 },
        ) { wanted ->
            asked += wanted
            if (ACCESS_FINE_LOCATION in wanted) shadowOf(context).grantPermissions(*wanted.toTypedArray())
            ACCESS_FINE_LOCATION in wanted
        }
        assertEquals(LocationAccess.LOCATION_ACCESS_NOT_ASKED, access())
        assertEquals(FollowGrant.FOLLOW_GRANT_GRANTED, ask(always = false).grant?.grant)
        assertEquals(LocationAccess.LOCATION_ACCESS_WHILE_OPEN, access())
        ask(always = true)
        ask(always = true)
        assertEquals(listOf(listOf(ACCESS_FINE_LOCATION, ACCESS_COARSE_LOCATION), listOf(ACCESS_BACKGROUND_LOCATION)), asked)
        assertEquals("a question refused once is asked on the phone's own page", 1, pages)
        shadowOf(context).grantPermissions(ACCESS_BACKGROUND_LOCATION)
        assertEquals(LocationAccess.LOCATION_ACCESS_GRANTED, access())
    }

    @Test
    fun deniedAccessAndMissingWindowDoNotStartARead() = runTest {
        assertEquals(EffectReason.NO_WINDOW, currentLocation(context, connect, foreground) { null }.failed?.reason)
        val denied = currentLocation(context, connect, foreground) { false }
        assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, denied.grant?.grant)
        assertEquals(denied, read())
        foreground.value = false
        assertEquals(EffectReason.NO_WINDOW, currentLocation(context, connect, foreground) { error("No UI") }.failed?.reason)
        allow()
        assertEquals(EffectReason.NO_WINDOW, read().failed?.reason)
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun disabledLocationAndIgnoredAppOpsReturnNoCoordinates() = runTest {
        phone.setLocationEnabled(false)
        assertEquals(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, existingStoreGrant(context, "location"))
        val connectOff = currentLocation(context, connect, foreground) { error("Services are off") }
        assertEquals(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, connectOff.grant?.grant)
        allow()
        assertEquals(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, read().grant?.grant)
        phone.setLocationEnabled(true)
        val ops = shadowOf(context.getSystemService(AppOpsManager::class.java))
        val op = requireNotNull(AppOpsManager.permissionToOp(ACCESS_COARSE_LOCATION))
        ops.setMode(op, Process.myUid(), context.packageName, AppOpsManager.MODE_IGNORED)
        assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, read().grant?.grant)
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun oneFreshApproximateFixAndNoWatch() = runTest {
        allow()
        val answer = async { read() }
        runCurrent()
        assertEquals(1, phone.getLocationUpdateListeners(FUSED_PROVIDER).size)
        val sample = fix()
        phone.simulateLocation(FUSED_PROVIDER, sample)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(
            ShellPosition(latitude = sample.latitude, longitude = sample.longitude, accuracy_m = 2_000.0, measured_at_ms = sample.time),
            answer.await().position,
        )
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun losingPermissionWhileWaitingDiscardsTheFix() = runTest {
        allow()
        phone.setProviderEnabled(FUSED_PROVIDER, false)
        val answer = async { read() }
        runCurrent()
        assertEquals(1, phone.getLocationUpdateListeners(NETWORK_PROVIDER).size)
        shadowOf(context).denyPermissions(ACCESS_COARSE_LOCATION)
        phone.simulateLocation(NETWORK_PROVIDER, fix(NETWORK_PROVIDER))
        shadowOf(Looper.getMainLooper()).idle()
        val refused = answer.await()
        assertEquals(FollowGrant.FOLLOW_GRANT_REFUSED, refused.grant?.grant)
        assertNull(refused.position)
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun pauseAndCancellationBothStopTheProvider() = runTest {
        allow()
        val paused = async { read() }
        runCurrent()
        assertEquals(1, phone.locationUpdateListeners.size)
        foreground.value = false
        assertEquals(EffectReason.NO_WINDOW, paused.await().failed?.reason)
        assertEquals(0, phone.locationUpdateListeners.size)
        foreground.value = true
        val cancelled = async { read() }
        runCurrent()
        assertEquals(1, phone.locationUpdateListeners.size)
        cancelled.cancelAndJoin()
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun unansweredRequestsTimeOutWithoutLeavingAListener() = runTest {
        allow()
        assertEquals(EffectReason.UNAVAILABLE, read().failed?.reason)
        assertEquals(0, phone.locationUpdateListeners.size)
    }

    @Test
    fun missingAccuracyInvalidCoordinatesAndStaleReadingsAreRejected() {
        assertNull(fix().apply { removeAccuracy() }.currentPosition())
        assertNull(fix().apply { accuracy = Float.NaN }.currentPosition())
        assertNull(fix().apply { accuracy = -1f }.currentPosition())
        assertNull(fix().apply { latitude = 91.0 }.currentPosition())
        assertNull(fix().apply { longitude = Double.NaN }.currentPosition())
        assertNull(fix().apply { time -= 120_000 }.currentPosition())
        assertNull(fix().apply { time += 120_000 }.currentPosition())
        assertNull(fix().apply { elapsedRealtimeNanos -= 120_000_000_000L }.currentPosition())
    }
}
