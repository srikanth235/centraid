package org.centraid.android

import android.app.Application
import android.content.res.Configuration
import org.centraid.android.glance.MemberWidgets

/**
 * THE APPLICATION OPENS NOTHING (#1020, R-1020-24; #1135).
 *
 * An `Application.onCreate` that opened the core would make every Share, Autofill and Widget
 * process — which share this class — an opener. The process's one session
 * (`session/AppSession.kt`) is opened by whoever first needs it: the activity, or a background
 * window the operating system granted with no activity at all (`backup/PassWork.kt`'s
 * `CentraidSyncWorker`), and the passes themselves are Rust's (`crates/screens/src/passes`).
 */
public class CentraidApplication : Application() {
    private val drawn by lazy { Configuration(resources.configuration) }

    override fun onCreate() {
        super.onCreate()
        drawn
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (drawn.updateFrom(newConfig) and MemberWidgets.LOOKS != 0) MemberWidgets.redraw(this)
    }
}
