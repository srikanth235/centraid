package org.centraid.android.notify

import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.app.NotificationChannel
import android.app.NotificationManager
import android.location.Location
import centraid.core.v1.LocationAccess
import centraid.core.v1.PendingNotification
import centraid.core.v1.PendingPlace
import centraid.core.v1.ScheduleNotifications
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class PlaceWatchTest {
    private val app = RuntimeEnvironment.getApplication()
    private val manager = app.getSystemService(NotificationManager::class.java)
    private val store = NotifyStore(app)
    private val market = PendingPlace(lat = 12.97, lon = 77.59, radius_m = 150.0)

    private fun hold(vararg places: PendingNotification, here: Location? = null) {
        manager.createNotificationChannel(NotificationChannel(Notify.CHANNEL, "Reminders", NotificationManager.IMPORTANCE_DEFAULT))
        shadowOf(app).grantPermissions(ACCESS_FINE_LOCATION)
        assertTrue(store.setActiveOwner(OWNER))
        assertTrue(store.save(ScheduleNotifications(all = places.toList(), owner_vault_id = OWNER)))
        settle(here)
    }

    private fun settle(here: Location?): Int {
        var looks = 0
        runBlocking {
            PlaceWatch.settle(app) {
                looks += 1
                here
            }
        }
        return looks
    }

    private fun at(place: PendingPlace) = Location("test").apply {
        latitude = place.lat
        longitude = place.lon
    }

    private fun rang(): Boolean = manager.activeNotifications.isNotEmpty().also { manager.cancelAll() }

    @Test
    fun anArrivalRingsOnEachVisitAndNotWhileStillThere() {
        hold(item("task|enter", market))
        Notify.crossed(app, "task|enter", entering = true)
        assertTrue(rang())
        Notify.crossed(app, "task|enter", entering = true)
        assertFalse("the system says it again when the place is set again", rang())
        Notify.crossed(app, "task|enter", entering = false)
        assertFalse(rang())
        Notify.crossed(app, "task|enter", entering = true)
        assertTrue(rang())
    }

    @Test
    fun leavingRingsOnlyOnTheWayOut() {
        hold(item("task|leave", market.copy(leave = true)))
        Notify.crossed(app, "task|leave", entering = true)
        assertFalse(rang())
        Notify.crossed(app, "task|leave", entering = false)
        assertTrue(rang())
    }

    @Test
    fun aPhoneAlreadyThereHasNotArrived() {
        hold(item("task|there", market), here = at(market))
        Notify.crossed(app, "task|there", entering = true)
        assertFalse(rang())
        Notify.crossed(app, "task|there", entering = false)
        Notify.crossed(app, "task|there", entering = true)
        assertTrue(rang())
        hold(item("task|away", market), here = at(market.copy(lat = 13.2)))
        Notify.crossed(app, "task|away", entering = true)
        assertTrue(rang())
    }

    @Test
    fun aWatchedPlaceIsNotSetAgainUntilTheSystemForgetsIt() {
        val place = item("task|once", market)
        hold(place)
        assertEquals("the place is watched", 0, settle(at(market)))
        PlaceWatch.release(app, store, place.notification_id)
        assertEquals("the system forgot it", 1, settle(at(market)))
    }

    @Test
    fun aPlaceStaysRecordedAcrossARestartAndIsSilentOnceDropped() {
        val place = item("task|kept", market)
        hold(place)
        Notify.rearm(app)
        assertEquals(listOf(place), store.load(OWNER).all)
        assertFalse(rang())
        PlaceWatch.release(app, store, place.notification_id)
        assertTrue(store.save(ScheduleNotifications(owner_vault_id = OWNER)))
        Notify.crossed(app, place.notification_id, entering = true)
        assertFalse(rang())
    }

    @Test
    fun whatThePhoneAllowsIsSaidAsItIs() {
        fun access(on: Boolean = true, fine: Boolean = false, coarse: Boolean = false, always: Boolean = false, asked: Boolean = true) =
            PlaceWatch.access(on, fine, coarse, always, asked)
        assertEquals(LocationAccess.LOCATION_ACCESS_SWITCHED_OFF, access(on = false, fine = true, always = true))
        assertEquals(LocationAccess.LOCATION_ACCESS_NOT_ASKED, access(coarse = true, asked = false))
        assertEquals(LocationAccess.LOCATION_ACCESS_IMPRECISE, access(coarse = true))
        assertEquals(LocationAccess.LOCATION_ACCESS_DENIED, access())
        assertEquals(LocationAccess.LOCATION_ACCESS_WHILE_OPEN, access(fine = true, coarse = true))
        assertEquals(LocationAccess.LOCATION_ACCESS_GRANTED, access(fine = true, coarse = true, always = true))
    }

    private fun item(id: String, place: PendingPlace) =
        PendingNotification(notification_id = id, title = "Buy milk", place = place, owner_vault_id = OWNER)

    private companion object {
        const val OWNER = "place-watch"
    }
}
