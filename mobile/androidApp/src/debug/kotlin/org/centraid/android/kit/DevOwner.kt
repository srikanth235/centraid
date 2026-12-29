package org.centraid.android.kit

import android.content.Intent

/**
 * A test run over the demo vault answers the owner check itself and lets secure pages be captured.
 * The release source set holds the other half, which is always off.
 */
internal object DevOwner {
    private const val EXTRA = "org.centraid.DEV_OWNER"
    private const val SEED_EXTRA = "org.centraid.DEV_SEED"

    @Volatile
    var present: Boolean = false
        private set

    /**
     * The demo vault's seed, for every opener in the process: the core encrypts a sample only when it
     * is opened with this, and a background pass may open before the activity does.
     */
    @Volatile
    var seed: String? = null
        private set

    /** This launch's seed; one that brings none leaves [seed] as it was. */
    fun readSeed(intent: Intent?): String? =
        intent?.getStringExtra(SEED_EXTRA)?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }?.also { seed = it }

    fun read(intent: Intent?, demoSeed: String?) {
        present = demoSeed != null && intent?.getStringExtra(EXTRA) == "1"
    }
}
