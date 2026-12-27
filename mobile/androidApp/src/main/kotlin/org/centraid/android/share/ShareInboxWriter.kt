package org.centraid.android.share

import android.content.Context
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.URI
import java.security.SecureRandom
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

internal object ShareInboxWriter {
    const val INBOX_DIR: String = "share-inbox"
    const val MANIFEST_FILE: String = "manifest.json"
    const val PAYLOAD_FILE: String = "payload"
    const val MANIFEST_VERSION: Int = 1
    const val TYPE_FILE: String = "file"
    const val TYPE_TEXT: String = "text"
    const val TYPE_URL: String = "url"

    private const val STAGING_PREFIX: String = ".staging-"
    const val ABANDONED_STAGING_AGE_MS: Long = 24L * 60L * 60L * 1000L
    private const val CHUNK_BYTES: Int = 64 * 1024
    const val MAX_FILE_BYTES: Long = 512L * 1024L * 1024L
    const val MAX_TEXT_BYTES: Int = 1024 * 1024
    private val random = SecureRandom()
    private val drainLock = Mutex()

    suspend fun drainPending(inboxDir: File, drain: suspend (File) -> Unit) {
        drainLock.withLock {
            if (hasPendingItems(inboxDir)) drain(inboxDir)
        }
    }

    private fun validItemId(id: String): Boolean =
        id.isNotBlank() && !id.startsWith('.') && '/' !in id && '\\' !in id

    fun firstFailure(inbox: File, uuid: String): Boolean {
        if (!validItemId(uuid)) return true
        val item = File(inbox, uuid)
        return try {
            if (item.canonicalFile.parentFile != inbox.canonicalFile || !File(item, MANIFEST_FILE).isFile) return true
            File(item, ".reported").createNewFile()
        } catch (_: IOException) {
            true
        }
    }

    fun inboxDir(context: Context): File = File(context.applicationContext.filesDir, INBOX_DIR)

    fun hasPendingItems(inboxDir: File, nowMs: Long = System.currentTimeMillis()): Boolean {
        sweepAbandonedStaging(inboxDir, nowMs)
        if (!inboxDir.isDirectory) return false
        val children = inboxDir.listFiles() ?: return false
        return children.any { child ->
            child.isDirectory && !child.name.startsWith(".") && File(child, MANIFEST_FILE).isFile
        }
    }

    fun sweepAbandonedStaging(inboxDir: File, nowMs: Long = System.currentTimeMillis()): Int {
        if (!inboxDir.isDirectory) return 0
        val children = inboxDir.listFiles() ?: return 0
        var removed = 0
        for (child in children) {
            if (!child.isDirectory || !child.name.startsWith(STAGING_PREFIX)) continue
            val modified = child.lastModified()
            if (modified > 0L && nowMs - modified >= ABANDONED_STAGING_AGE_MS && child.deleteRecursively()) {
                removed++
            }
        }
        return removed
    }

    fun newUuidV7(nowMs: Long = System.currentTimeMillis()): String {
        val bytes = ByteArray(16)
        random.nextBytes(bytes)
        bytes[0] = ((nowMs ushr 40) and 0xFF).toByte()
        bytes[1] = ((nowMs ushr 32) and 0xFF).toByte()
        bytes[2] = ((nowMs ushr 24) and 0xFF).toByte()
        bytes[3] = ((nowMs ushr 16) and 0xFF).toByte()
        bytes[4] = ((nowMs ushr 8) and 0xFF).toByte()
        bytes[5] = (nowMs and 0xFF).toByte()
        bytes[6] = ((bytes[6].toInt() and 0x0F) or 0x70).toByte()
        bytes[8] = ((bytes[8].toInt() and 0x3F) or 0x80).toByte()
        val hex = StringBuilder(36)
        for (index in bytes.indices) {
            if (index == 4 || index == 6 || index == 8 || index == 10) hex.append('-')
            val value = bytes[index].toInt() and 0xFF
            hex.append(HEX[value ushr 4])
            hex.append(HEX[value and 0x0F])
        }
        return hex.toString()
    }

    fun classifyText(text: String): String {
        val trimmed = text.trim()
        if (trimmed.isEmpty() || trimmed.any(Char::isWhitespace)) return TYPE_TEXT
        val parsed = runCatching { URI(trimmed) }.getOrNull() ?: return TYPE_TEXT
        val scheme = parsed.scheme?.lowercase() ?: return TYPE_TEXT
        return if ((scheme == "http" || scheme == "https") && !parsed.host.isNullOrBlank()) {
            TYPE_URL
        } else {
            TYPE_TEXT
        }
    }

    fun writeTextOrUrl(
        inboxDir: File,
        text: String,
        fromApp: String = "",
        name: String = "",
        mime: String = "",
        receivedAtMs: Long = System.currentTimeMillis(),
        uuid: String = newUuidV7(receivedAtMs),
        maxBytes: Long = MAX_FILE_BYTES,
    ): File {
        val bytes = text.toByteArray(Charsets.UTF_8)
        require(bytes.size <= MAX_TEXT_BYTES && bytes.size <= maxBytes) { "shared text is too large" }
        val type = classifyText(text)
        val effectiveMime = mime.ifBlank {
            if (type == TYPE_URL) "text/uri-list" else "text/plain"
        }
        return writeItem(
            inboxDir = inboxDir,
            uuid = uuid,
            type = type,
            mime = effectiveMime,
            name = name,
            fromApp = fromApp,
            receivedAtMs = receivedAtMs,
        ) { out ->
            out.write(bytes)
        }
    }

    fun writeText(
        inboxDir: File,
        text: String,
        fromApp: String = "",
        name: String = "",
        mime: String = "text/plain",
        receivedAtMs: Long = System.currentTimeMillis(),
        uuid: String = newUuidV7(receivedAtMs),
    ): File = writeItem(
        inboxDir = inboxDir,
        uuid = uuid,
        type = TYPE_TEXT,
        mime = mime.ifBlank { "text/plain" },
        name = name,
        fromApp = fromApp,
        receivedAtMs = receivedAtMs,
    ) { out ->
        val bytes = text.toByteArray(Charsets.UTF_8)
        require(bytes.size <= MAX_TEXT_BYTES) { "shared text is too large" }
        out.write(bytes)
    }

    fun writeUrl(
        inboxDir: File,
        url: String,
        fromApp: String = "",
        name: String = "",
        mime: String = "text/uri-list",
        receivedAtMs: Long = System.currentTimeMillis(),
        uuid: String = newUuidV7(receivedAtMs),
    ): File = writeItem(
        inboxDir = inboxDir,
        uuid = uuid,
        type = TYPE_URL,
        mime = mime.ifBlank { "text/uri-list" },
        name = name,
        fromApp = fromApp,
        receivedAtMs = receivedAtMs,
    ) { out ->
        val bytes = url.trim().toByteArray(Charsets.UTF_8)
        require(bytes.size <= MAX_TEXT_BYTES) { "shared URL is too large" }
        out.write(bytes)
    }

    fun writeFile(
        inboxDir: File,
        source: InputStream,
        mime: String,
        name: String,
        fromApp: String = "",
        receivedAtMs: Long = System.currentTimeMillis(),
        uuid: String = newUuidV7(receivedAtMs),
        maxBytes: Long = MAX_FILE_BYTES,
    ): File = writeItem(
        inboxDir = inboxDir,
        uuid = uuid,
        type = TYPE_FILE,
        mime = mime.ifBlank { "application/octet-stream" },
        name = name,
        fromApp = fromApp,
        receivedAtMs = receivedAtMs,
    ) { out ->
        require(maxBytes in 0L..MAX_FILE_BYTES) { "invalid share size limit" }
        val buffer = ByteArray(CHUNK_BYTES)
        var totalBytes = 0L
        while (true) {
            val read = source.read(buffer)
            if (read <= 0) break
            if (read.toLong() > maxBytes - totalBytes) {
                throw IOException("shared file exceeds the size limit")
            }
            out.write(buffer, 0, read)
            totalBytes += read
        }
    }

    private fun writeItem(
        inboxDir: File,
        uuid: String,
        type: String,
        mime: String,
        name: String,
        fromApp: String,
        receivedAtMs: Long,
        writePayload: (FileOutputStream) -> Unit,
    ): File {
        require(validItemId(uuid)) { "invalid share-in item uuid" }
        if (!inboxDir.exists() && !inboxDir.mkdirs()) {
            throw IOException("could not create share inbox directory")
        }
        val stagingDir = File(inboxDir, "$STAGING_PREFIX$uuid")
        val finalDir = File(inboxDir, uuid)
        if (stagingDir.exists() && !stagingDir.deleteRecursively()) {
            throw IOException("could not clear stale share staging directory")
        }
        if (!stagingDir.mkdirs()) {
            throw IOException("could not create share staging directory")
        }
        try {
            writeAtomically(File(stagingDir, PAYLOAD_FILE), writePayload)
            val manifest = JSONObject()
                .put("v", MANIFEST_VERSION)
                .put("type", type)
                .put("uti_or_mime", mime)
                .put("name", name)
                .put("from_app", fromApp)
                .put("received_at", receivedAtMs)
            writeAtomically(File(stagingDir, MANIFEST_FILE)) { out ->
                out.write(manifest.toString().toByteArray(Charsets.UTF_8))
            }
            if (finalDir.exists() && !finalDir.deleteRecursively()) {
                throw IOException("could not replace existing share item directory")
            }
            if (!stagingDir.renameTo(finalDir)) {
                throw IOException("could not commit share item directory")
            }
            return finalDir
        } catch (error: Throwable) {
            stagingDir.deleteRecursively()
            throw error
        }
    }

    private fun writeAtomically(target: File, writer: (FileOutputStream) -> Unit) {
        val temp = File(target.parentFile, "${target.name}.tmp")
        try {
            FileOutputStream(temp).use { out ->
                writer(out)
                out.flush()
                out.fd.sync()
            }
            if (target.exists() && !target.delete()) {
                throw IOException("could not replace ${target.name}")
            }
            if (!temp.renameTo(target)) {
                throw IOException("could not rename ${temp.name} to ${target.name}")
            }
        } catch (error: Throwable) {
            temp.delete()
            throw error
        }
    }

    private const val HEX: String = "0123456789abcdef"
}
