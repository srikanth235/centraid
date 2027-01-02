package org.centraid.android.session

import org.centraid.design.KitWords
import org.json.JSONArray
import org.json.JSONObject
import android.provider.DocumentsContract
import java.security.MessageDigest
import java.util.LinkedHashMap

/** Persisted native content-page cursor. Core owns the independent source-ID proof pages. */
internal data class FileImportCursor(
    val next: Int = 0,
    val deferred: List<Int> = emptyList(),
    val retryDeferred: Boolean = false,
) {
    fun validFor(walk: FolderWalk): Boolean =
        walk.complete && walk.fingerprint.isNotBlank() && next in 0..walk.files.size &&
            deferred.size <= FileFollowPaging.MAX_DEFERRED_IDS && deferred.all { it in 0 until next } &&
            deferred.distinct().size == deferred.size && (!retryDeferred || deferred.isNotEmpty())
}

internal object FileFollowPaging {
    const val MAX_CURSOR_BYTES = 4096
    const val MAX_DEFERRED_IDS = 32

    fun checkpoint(walk: FolderWalk, cursor: FileImportCursor): String {
        require(cursor.validFor(walk)) { "invalid file cursor for this walk" }
        val encoded = JSONObject()
            .put("fingerprint", walk.fingerprint)
            .put("next", cursor.next)
            .put("deferred", JSONArray(cursor.deferred))
            .put("retry_deferred", cursor.retryDeferred)
            .toString()
        require(encoded.toByteArray(Charsets.UTF_8).size <= MAX_CURSOR_BYTES) { "file cursor is oversized" }
        return encoded
    }

    fun resume(walk: FolderWalk, token: String): FileImportCursor {
        val start = FileImportCursor()
        if (!walk.complete || token.isEmpty() || token.toByteArray(Charsets.UTF_8).size > MAX_CURSOR_BYTES) return start
        val json = try {
            JSONObject(token)
        } catch (_: org.json.JSONException) {
            return start
        }
        if (json.opt("fingerprint") != walk.fingerprint) return start
        val pending = json.optJSONArray("deferred") ?: return start
        if (pending.length() > MAX_DEFERRED_IDS) return start
        val cursor = FileImportCursor(
            next = json.opt("next") as? Int ?: return start,
            deferred = List(pending.length()) { pending.opt(it) as? Int ?: return start },
            retryDeferred = json.opt("retry_deferred") as? Boolean ?: return start,
        )
        return cursor.takeIf { it.validFor(walk) } ?: start
    }

    fun gonePage(knownIds: List<String>, currentIds: Set<String>, walkComplete: Boolean): List<String> =
        if (walkComplete) knownIds.filter { it !in currentIds } else emptyList()

    fun walkMetadata(
        label: String,
        rootId: String,
        children: (String, (FolderDocument) -> Boolean) -> Unit,
    ): FolderWalk {
        val pending = ArrayDeque<PendingDirectory>()
        pending.add(PendingDirectory(rootId, "", 0))
        val visited = mutableSetOf(rootId)
        val files = mutableListOf<FolderEntry>()
        val fingerprintRows = mutableListOf<String>()
        var entries = 0
        var metadataBytes = 0L
        var complete = true
        while (pending.isNotEmpty()) {
            val directory = pending.removeFirst()
            fun process(child: FolderDocument): Boolean {
                entries++
                if (entries > MAX_TREE_ENTRIES) {
                    complete = false
                    return false
                }
                val name = child.name
                if (name.isBlank() || name.startsWith(".")) return true
                if ('/' in name) {
                    complete = false
                    return false
                }
                val relativePath = directory.prefix + name
                val fingerprintRow = listOf(
                    relativePath,
                    child.documentId,
                    child.mediaType,
                    child.size.toString(),
                    child.lastModified.toString(),
                ).joinToString("\u0000")
                metadataBytes += fingerprintRow.toByteArray(Charsets.UTF_8).size
                if (relativePath.toByteArray(Charsets.UTF_8).size > MAX_CURSOR_BYTES || metadataBytes > MAX_TREE_METADATA_BYTES) {
                    complete = false
                    return false
                }
                fingerprintRows += fingerprintRow
                if (child.mediaType == DocumentsContract.Document.MIME_TYPE_DIR) {
                    if (directory.depth >= MAX_TREE_DEPTH || !visited.add(child.documentId)) {
                        complete = false
                        return false
                    }
                    pending.add(PendingDirectory(child.documentId, "$relativePath/", directory.depth + 1))
                } else {
                    val folderPath = directory.prefix.trimEnd('/')
                    files += FolderEntry(relativePath, child.documentId, name, child.mediaType, child.size, child.lastModified, folderPath)
                    if (files.size > MAX_FILES) {
                        complete = false
                        return false
                    }
                }
                return true
            }
            children(directory.documentId, ::process)
            if (!complete) break
        }
        val fingerprint = if (complete) fingerprint(fingerprintRows) else ""
        return FolderWalk(
            label = label.ifBlank { KitWords.FOLDER_FALLBACK },
            files = files.sortedBy(FolderEntry::externalId),
            fingerprint = fingerprint,
            complete = complete,
            estimatedBytes = metadataBytes + entries * 128L,
        )
    }

    private fun fingerprint(rows: List<String>): String {
        val digest = MessageDigest.getInstance("SHA-256")
        rows.sorted().forEach { row ->
            val bytes = row.toByteArray(Charsets.UTF_8)
            digest.update((bytes.size ushr 24).toByte())
            digest.update((bytes.size ushr 16).toByte())
            digest.update((bytes.size ushr 8).toByte())
            digest.update(bytes.size.toByte())
            digest.update(bytes)
        }
        return digest.digest().joinToString("") { byte -> "%02x".format(byte) }
    }

    private data class PendingDirectory(val documentId: String, val prefix: String, val depth: Int)

    private const val MAX_TREE_ENTRIES = 10_000
    private const val MAX_TREE_DEPTH = 64
    private const val MAX_TREE_METADATA_BYTES = 8L * 1024L * 1024L
    private const val MAX_FILES = 5_000
}

internal data class FolderDocument(
    val documentId: String,
    val name: String,
    val mediaType: String,
    val size: Long,
    val lastModified: Long,
)

internal data class FolderEntry(
    val externalId: String,
    val documentId: String,
    val name: String,
    val mediaType: String,
    val size: Long,
    val lastModified: Long,
    val folderPath: String = "",
)

internal data class FolderWalk(
    val label: String,
    val files: List<FolderEntry>,
    val fingerprint: String,
    val complete: Boolean,
    val estimatedBytes: Long,
) {
    val externalIds: Set<String> by lazy(LazyThreadSafetyMode.PUBLICATION) {
        files.mapTo(mutableSetOf(), FolderEntry::externalId)
    }
}

/** A small process-only cache so Core's independent proof/import pages do not rewalk every tree. */
internal class BoundedWalkCache<K : Any, V : Any>(
    private val maxEntries: Int,
    private val maxWeightBytes: Long,
    private val weightOf: (V) -> Long,
) {
    private data class Entry<V>(val value: V, val weight: Long)
    private val entries = LinkedHashMap<K, Entry<V>>(16, 0.75f, true)
    private var totalWeight = 0L

    @Synchronized
    fun getOrLoad(key: K, load: () -> V): V {
        entries[key]?.let { return it.value }
        val value = load()
        val weight = weightOf(value).coerceAtLeast(0L)
        if (weight > maxWeightBytes) return value
        entries[key] = Entry(value, weight)
        totalWeight += weight
        while (entries.size > maxEntries || totalWeight > maxWeightBytes) {
            val eldest = entries.entries.iterator()
            if (!eldest.hasNext()) break
            totalWeight -= eldest.next().value.weight
            eldest.remove()
        }
        return value
    }

    @Synchronized
    fun remove(key: K) {
        totalWeight -= entries.remove(key)?.weight ?: 0L
    }
}
