package org.centraid.android.kit

import android.content.Intent

internal object DevOwner {
    const val present: Boolean = false
    val seed: String? = null

    @Suppress("UNUSED_PARAMETER")
    fun readSeed(intent: Intent?): String? = null

    @Suppress("UNUSED_PARAMETER")
    fun read(intent: Intent?, demoSeed: String?) = Unit
}
