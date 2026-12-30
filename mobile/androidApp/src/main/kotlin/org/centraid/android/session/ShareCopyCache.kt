package org.centraid.android.session

import android.content.Context
import java.io.File
import java.util.UUID

/** Cache leases for files handed to another app through FileProvider. */
internal object ShareCopyCache {
    private val lock = Any()
    private val retained = mutableSetOf<String>()

    private fun root(context: Context) = File(context.applicationContext.cacheDir, "shared-copies")

    fun create(context: Context, retainUntilReturn: Boolean = false): File {
        sweep(context)
        return synchronized(lock) {
            File(root(context), UUID.randomUUID().toString()).apply {
                check(mkdirs()) { "could not create a share copy directory" }
                if (retainUntilReturn) retained += absolutePath
            }
        }
    }

    /**
     * Where the camera writes a page or a photo for this app. The camera stands in front of the app then,
     * so no sweep of the copies on their way out may reach it.
     */
    fun captures(context: Context): File = File(context.applicationContext.cacheDir, "camera-captures")

    /** Where an edited copy is written before the vault takes it. A share during the writing must not reach it. */
    fun edits(context: Context): File = File(context.applicationContext.cacheDir, "photo-edits")

    fun retain(directory: File) {
        synchronized(lock) { retained += directory.absolutePath }
    }

    fun discard(directory: File) {
        synchronized(lock) { retained.remove(directory.absolutePath) }
        directory.deleteRecursively()
    }

    /** Called at shell startup and after returning from the Android share target. */
    fun sweep(context: Context, clearRetained: Boolean = false) {
        val abandoned = synchronized(lock) {
            if (clearRetained) retained.clear()
            root(context).listFiles()?.filterNot { it.absolutePath in retained }
        }
        abandoned?.forEach { it.deleteRecursively() }
    }
}
