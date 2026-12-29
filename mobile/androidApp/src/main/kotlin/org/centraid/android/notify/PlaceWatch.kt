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
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.centraid.android.session.FIX_TIMEOUT_MS
import org.centraid.android.session.has
import org.centraid.android.session.oneFix

/**
 * The places this phone watches for a reminder, by the system's own proximity alerts and without
 * Play services. Rust says which. The system keeps an alert while Centraid is closed, and loses it
 * when the phone restarts or the app is replaced.
 */
internal object PlaceWatch {
    private const val FRESH_NS = 120_000_000_000L

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val setting = Mutex()
    private val edge = Any()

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

    /** Asks the system to watch every recorded place it does not watch yet. */
    fun keep(context: Context): Job = scope.launch { settle(context.applicationContext) }

    internal suspend fun settle(context: Context, where: suspend () -> Location? = { context.here() }) = setting.withLock {
        val store = NotifyStore(context)
        if (!context.has(ACCESS_FINE_LOCATION) || unwatched(context, store).isEmpty()) return@withLock
        // Where the phone is comes first: the system says "entering" for a phone that is already there.
        val here = where()
        synchronized(edge) { unwatched(context, store).forEach { watch(context, store, it, here) } }
    }

    /** The system forgets the pending intent together with the place, and only then. */
    private fun unwatched(context: Context, store: NotifyStore): List<PendingNotification> =
        store.load(store.activeOwner()).all.filter {
            it.place != null && crossing(context, it.notification_id, PendingIntent.FLAG_NO_CREATE) == null
        }

    @SuppressLint("MissingPermission")
    private fun watch(context: Context, store: NotifyStore, item: PendingNotification, here: Location?) {
        val place = item.place ?: return
        val crossing = crossing(context, item.notification_id) ?: return
        val manager = context.getSystemService(LocationManager::class.java) ?: return
        here?.let { store.setInside(item.notification_id, it.isAt(place)) }
        try {
            manager.addProximityAlert(place.lat, place.lon, place.radius_m.toFloat(), -1, crossing)
        } catch (_: SecurityException) {
            crossing.cancel()
        }
    }

    /** The record drops a place before this does, so a place being set at the same moment is not set after it. */
    fun release(context: Context, store: NotifyStore, notificationId: String) = synchronized(edge) {
        crossing(context, notificationId, PendingIntent.FLAG_NO_CREATE)?.let { crossing ->
            context.getSystemService(LocationManager::class.java)?.removeProximityAlert(crossing)
            crossing.cancel()
        }
        store.setInside(notificationId, false)
    }

    /** The system also says "entering" for a phone that is there when the alert is set, which is no arrival. */
    fun rings(place: PendingPlace, entering: Boolean, wasInside: Boolean): Boolean =
        if (place.leave) !entering else entering && !wasInside

    @SuppressLint("MissingPermission")
    private suspend fun Context.here(): Location? {
        val manager = getSystemService(LocationManager::class.java) ?: return null
        val now = SystemClock.elapsedRealtimeNanos()
        return manager.getProviders(true)
            .mapNotNull { runCatching { manager.getLastKnownLocation(it) }.getOrNull() }
            .maxByOrNull(Location::getElapsedRealtimeNanos)
            ?.takeIf { now - it.elapsedRealtimeNanos <= FRESH_NS }
            ?: withTimeoutOrNull(FIX_TIMEOUT_MS) { oneFix(precise = true) }
    }

    private fun Location.isAt(place: PendingPlace): Boolean {
        val apart = FloatArray(1)
        Location.distanceBetween(latitude, longitude, place.lat, place.lon, apart)
        return apart[0] <= place.radius_m
    }

    private fun crossing(
        context: Context,
        notificationId: String,
        flag: Int = PendingIntent.FLAG_UPDATE_CURRENT,
    ): PendingIntent? = PendingIntent.getBroadcast(
        context,
        NotifyPlan.requestCode(notificationId),
        Intent(context, NotifyPlaceReceiver::class.java)
            .setData(Notify.uriOf("place", notificationId, ""))
            .putExtra(Notify.EXTRA_ID, notificationId),
        // The system writes the way of the crossing into this intent, so it cannot be immutable.
        flag or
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
