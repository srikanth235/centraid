package dev.centraid.android.kit

import android.app.Activity
import android.os.Build
import centraid.core.v1.HapticKind
import java.time.Duration
import java.time.Instant

/**
 * THE LAUNCH'S ONE TICK (#1273): a soft haptic as the splash's last room lands, on Android 12 and
 * later, where the system plays the animated splash. The splash is taken down at once when the first
 * frame is up (it is never held), so the tick is only timed against the animation the system reports,
 * and skipped when none played.
 */
internal object LaunchTick {
    fun arm(activity: Activity, coldOpen: Boolean) {
        if (!coldOpen || Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return
        val view = activity.window.decorView
        activity.splashScreen.setOnExitAnimationListener { splash ->
            val started = splash.iconAnimationStart
            val length = splash.iconAnimationDuration
            splash.remove()
            if (started != null && length != null) {
                val wait = remaining(started, length, Instant.now())
                if (wait >= 0) {
                    view.postDelayed({ view.performHapticFeedback(hapticOf(HapticKind.HAPTIC_KIND_SELECTION)) }, wait)
                }
            }
        }
    }

    /** Milliseconds from [now] to the end of an animation that began at [started] and runs [length]; -1 when it has ended. */
    fun remaining(started: Instant, length: Duration, now: Instant): Long {
        val left = Duration.between(now, started.plus(length)).toMillis()
        return if (left < 0) -1 else minOf(left, CourtyardTiming.LIMIT_MS.toLong())
    }
}
