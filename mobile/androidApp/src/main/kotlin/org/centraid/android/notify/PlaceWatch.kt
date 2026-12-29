package org.centraid.android.notify

import android.Manifest.permission.ACCESS_BACKGROUND_LOCATION
import android.Manifest.permission.ACCESS_COARSE_LOCATION
import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.annotation.SuppressLint
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.location.Location
import android.location.LocationManager
import android.os.Build
import android.os.SystemClock
import androidx.core.location.LocationManagerCompat
import centraid.core.v1.LocationAccess
import centraid.core.v1.PendingNotification
import centraid.core.v1.PendingPlace
import java.util.concurrent.ConcurrentHashMap
import org.centraid.android.session.has

/**
 * The places this phone watches for a reminder, by the system's own proximity alerts and without
 * Play services. Rust says which. The system keeps an alert while Centraid is closed, and loses it
 * when the phone restarts or the app is replaced.
 */
internal object PlaceWatch {
    private const val FRESH_NS = 120_000_000_000L

    /** Held by this process: setting an alert again makes the system forget which side the phone is on. */
    private val watched: MutableSet<String> = ConcurrentHashMap.newKeySet()

    fun access(context: Context, asked: Boolean): LocationAccess {
        val manager = context.getSystemService(LocationManager::class.java)
        return access(
            on = manager != null && LocationManagerCompat.isLocationEnabled(manager),
            fine = context.has(ACCESS_FINE_LOCATION),
            coarse = context.has(ACCESS_COARSE_LOCATION),
            always = Build.VERSION.SDK_INT < Build.VERSION_CODES.Q || context.has(ACCESS_BACKGROUND_LOCATION),
            asked = asked,
        )
    }

    fun access(on: Boolean, fine: Boolean, coarse: Boolean, always: Boolean, asked: Boolean): LocationAccess = when {
        !on -> LocationAccess.LOCATION_ACCESS_SWITCHED_OFF
        fine && always -> LocationAccess.LOCATION_ACCESS_GRANTED
        fine -> LocationAccess.LOCATION_ACCESS_WHILE_OPEN
        !asked -> LocationAccess.LOCATION_ACCESS_NOT_ASKED
        coarse -> LocationAccess.LOCATION_ACCESS_IMPRECISE
        else -> LocationAccess.LOCATION_ACCESS_DENIED
    }

    @SuppressLint("MissingPermission")
    fun watch(context: Context, store: NotifyStore, item: PendingNotification) {
        val place = item.place ?: return
        val id = item.notification_id
        if (id in watched || !context.has(ACCESS_FINE_LOCATION)) return
        val manager = context.getSystemService(LocationManager::class.java) ?: return
        seenInside(manager, place)?.let { store.setInside(id, it) }
        try {
            manager.addProximityAlert(place.lat, place.lon, place.radius_m.toFloat(), -1, crossing(context, id))
            watched += id
        } catch (_: SecurityException) {
            watched -= id
        }
    }

    fun release(context: Context, store: NotifyStore, notificationId: String) {
        val crossing = crossing(context, notificationId)
        context.getSystemService(LocationManager::class.java)?.removeProximityAlert(crossing)
        crossing.cancel()
        watched -= notificationId
        store.setInside(notificationId, false)
    }

    /** The system also says "entering" for a phone that is there when the alert is set, which is no arrival. */
    fun rings(place: PendingPlace, entering: Boolean, wasInside: Boolean): Boolean =
        if (place.leave) !entering else entering && !wasInside

    @SuppressLint("MissingPermission")
    private fun seenInside(manager: LocationManager, place: PendingPlace): Boolean? {
        val now = SystemClock.elapsedRealtimeNanos()
        val seen = manager.getProviders(true)
            .mapNotNull { runCatching { manager.getLastKnownLocation(it) }.getOrNull() }
            .maxByOrNull(Location::getElapsedRealtimeNanos)
            ?.takeIf { now - it.elapsedRealtimeNanos <= FRESH_NS } ?: return null
        val apart = FloatArray(1)
        Location.distanceBetween(seen.latitude, seen.longitude, place.lat, place.lon, apart)
        return apart[0] <= place.radius_m
    }

    private fun crossing(context: Context, notificationId: String): PendingIntent = PendingIntent.getBroadcast(
        context,
        NotifyPlan.requestCode(notificationId),
        Intent(context, NotifyPlaceReceiver::class.java)
            .setData(Notify.uriOf("place", notificationId, ""))
            .putExtra(Notify.EXTRA_ID, notificationId),
        // The system writes the way of the crossing into this intent, so it cannot be immutable.
        PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0,
    )
}

public class NotifyPlaceReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(Notify.EXTRA_ID) ?: return
        if (!intent.hasExtra(LocationManager.KEY_PROXIMITY_ENTERING)) return
        Notify.crossed(context, id, intent.getBooleanExtra(LocationManager.KEY_PROXIMITY_ENTERING, false))
    }
}
