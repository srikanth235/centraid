package dev.centraid.android.session

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.provider.MediaStore
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import centraid.core.v1.RollRefsRequest
import dev.centraid.android.backup.LibraryRefs
import dev.centraid.core.CentraidCore
import dev.centraid.core.CoreOutcome
import kotlinx.coroutines.CancellationException

/**
 * WHICH KNOWN CAMERA-ROLL PHOTOS THE LIBRARY POSITIVELY SAYS ARE GONE (#1219). MediaStore names no
 * deleted id, so after a change the shell asks the core for the refs it knows, a bounded page at a
 * time, and asks the library about each page. Only a ref the library answers without is reported
 * (`gone`), and only under FULL media access: a partial grant, a failed query or a failed page
 * reports nothing, never a guess.
 */
internal object RollDeletions {
    private const val PAGE = 100
    private const val MAX_PAGES = 5

    /** Whether this phone grants the whole library (images and video), not a picked selection. */
    internal fun hasFullAccess(sdk: Int, granted: (String) -> Boolean): Boolean =
        if (sdk >= Build.VERSION_CODES.TIRAMISU) {
            granted(Manifest.permission.READ_MEDIA_IMAGES) && granted(Manifest.permission.READ_MEDIA_VIDEO)
        } else {
            granted(Manifest.permission.READ_EXTERNAL_STORAGE)
        }

    /**
     * The refs of every page `known` yields that `present` does not list. `known(after)` answers a
     * page and the cursor of the next (empty at the end); `present(refs)` answers the subset of
     * [refs] the library holds, or throws. A failed query
     * answers nothing for the batch. A successful batch returns the next cursor or the end.
     */
    internal data class Scan(val gone: List<String>, val next: String?) {
        val complete: Boolean get() = next == ""
    }

    internal suspend fun absent(
        fullAccess: Boolean,
        known: suspend (after: String) -> Pair<List<String>, String>?,
        present: (List<String>) -> Set<String>,
    ): List<String> = scan(fullAccess, known, present).gone

    internal suspend fun scan(
        fullAccess: Boolean,
        known: suspend (after: String) -> Pair<List<String>, String>?,
        present: (List<String>) -> Set<String>,
        start: String = "",
    ): Scan {
        if (!fullAccess) return Scan(emptyList(), null)
        val gone = ArrayList<String>()
        var after = start
        repeat(MAX_PAGES) {
            val (refs, next) = known(after) ?: return Scan(emptyList(), null)
            val held = try {
                present(refs)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                return Scan(emptyList(), null)
            }
            gone += refs.filter { it !in held && LibraryRefs.row(it) != null }
            if (next.isEmpty()) return Scan(gone, "")
            if (next <= after) return Scan(emptyList(), null)
            after = next
        }
        return Scan(gone, after)
    }

    suspend fun scan(context: Context, core: CentraidCore, start: String): Scan {
        fun fullAccess() = hasFullAccess(Build.VERSION.SDK_INT) {
            context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED
        }
        val scan = scan(
            fullAccess = fullAccess(),
            start = start,
            known = { after ->
                val answer = core.call(Envelope(request = Request(roll_refs = RollRefsRequest(after = after, limit = PAGE))))
                (answer as? CoreOutcome.Answered)?.value?.response?.roll_refs?.let { it.os_refs to it.next }
            },
            present = { refs -> presentIn(context, refs) },
        )
        return if (fullAccess()) scan else Scan(emptyList(), null)
    }

    /** The refs of [refs] MediaStore lists, one query per kind; a query that fails throws. */
    internal fun presentIn(context: Context, refs: List<String>): Set<String> {
        val rows = refs.mapNotNull { ref -> LibraryRefs.row(ref)?.let { ref to it } }
        val found = HashSet<String>()
        for ((volume, volumeRows) in rows.groupBy { it.second.volume }) {
            val files = MediaStore.Files.getContentUri(volume)
            for (chunk in volumeRows.chunked(PAGE)) {
                val ids = chunk.map { it.second.id.toString() }
                val marks = ids.joinToString(",") { "?" }
                context.contentResolver.query(
                    files,
                    arrayOf(MediaStore.Files.FileColumns._ID, MediaStore.Files.FileColumns.MEDIA_TYPE),
                    "${MediaStore.Files.FileColumns._ID} IN ($marks)", ids.toTypedArray(), null,
                ).requireStoreRead().use { cursor ->
                    while (cursor.moveToNext()) {
                        val video = cursor.getInt(1) == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
                        found += LibraryRefs.of(video, cursor.getLong(0), volume)
                    }
                }
            }
        }
        return found
    }
}
