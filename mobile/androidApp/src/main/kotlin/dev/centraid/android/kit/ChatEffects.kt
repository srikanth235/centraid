package dev.centraid.android.kit

import android.content.Context
import centraid.core.v1.DeleteModelFile
import centraid.core.v1.EffectDone
import centraid.core.v1.EffectFailed
import centraid.core.v1.EffectResult
import java.io.File

/** Where the model bundle and the KV-cartridge cache live: `noBackupFilesDir`, so half a gigabyte that can be fetched again never rides in Auto Backup. */
internal object ChatModelStore {
    fun directory(context: Context): File = File(context.noBackupFilesDir, "models")

    fun cacheDirectory(context: Context): File = File(directory(context), "kv-cache")

    fun prepare(context: Context) {
        cacheDirectory(context).mkdirs()
    }

    /** Rust's `models_dir` is never trusted to point anywhere but this phone's models directory. */
    fun deleteFile(context: Context, modelsDir: String, name: String): Boolean {
        val directory = directory(context).canonicalFile
        if (File(modelsDir).canonicalFile != directory) return false
        if (name.isEmpty() || name == "." || name == ".." || name.contains('/') || name.contains('\\')) return false
        val target = File(directory, name).canonicalFile
        if (target.parentFile != directory) return false
        val gone = !target.exists() || target.delete()
        if (gone) ChatDeviceFacts.filesChanged()
        return gone
    }
}

internal object ChatEffects {
    fun deleteModelFile(context: Context, asked: DeleteModelFile): EffectResult =
        if (ChatModelStore.deleteFile(context, asked.models_dir, asked.file_name)) EffectResult(done = EffectDone())
        else EffectResult(failed = EffectFailed(reason = EffectReason.UNWRITABLE))
}
