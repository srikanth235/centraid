package org.centraid.android.theme

import android.content.Context
import org.centraid.android.room.RoomClient

/** The core keeps the choice beside the vault, which opens after the first frame, so the last one is drawn until then. */
internal object LastAppearance {
    private const val FILE = "centraid.appearance"
    private const val VALUE = "value"

    fun read(context: Context): String =
        prefs(context).getString(VALUE, null) ?: RoomClient.APPEARANCE_SYSTEM

    fun keep(context: Context, value: String) {
        if (read(context) != value) prefs(context).edit().putString(VALUE, value).apply()
    }

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)
}
