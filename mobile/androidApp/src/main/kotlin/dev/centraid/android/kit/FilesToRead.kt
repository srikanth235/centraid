package dev.centraid.android.kit

import android.content.Context
import java.io.File
import java.util.UUID

/** Private copies of files the core reads and deletes. They may hold another app's passwords. */
internal object FilesToRead {
    private fun root(context: Context) = File(context.applicationContext.cacheDir, "files-to-read")

    fun create(context: Context): File {
        val root = root(context)
        check(root.isDirectory || root.mkdirs()) { "could not create the folder for files to read" }
        return File(root, UUID.randomUUID().toString())
    }

    /** At startup only: a copy may still wait for the owner's check while the app is behind it. */
    fun removeAbandoned(context: Context) {
        root(context).deleteRecursively()
    }
}
