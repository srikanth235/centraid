package org.centraid.android.kit

import android.content.Intent

/**
 * A test run over the demo vault answers the owner check itself and lets secure pages be captured.
 * The release source set holds the other half, which is always off.
 */
internal object DevOwner {
    private const val EXTRA = "org.centraid.DEV_OWNER"

    @Volatile
    var present: Boolean = false
        private set

    fun read(intent: Intent?, demoSeed: String?) {
        present = demoSeed != null && intent?.getStringExtra(EXTRA) == "1"
    }
}
