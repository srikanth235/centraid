package dev.centraid.android.kit

import android.content.ClipData
import android.os.PersistableBundle

/** Android reads this description extra on supported API levels; unknown extras are harmless below 33. */
internal object ClipboardSensitivity {
    private const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"

    fun mark(clip: ClipData) {
        val extras = clip.description.extras ?: PersistableBundle()
        extras.putBoolean(EXTRA_IS_SENSITIVE, true)
        clip.description.extras = extras
    }
}
