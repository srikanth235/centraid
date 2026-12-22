package dev.centraid.android.session

import android.Manifest
import android.content.Context
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.os.Build
import android.provider.MediaStore
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import centraid.core.v1.RollRefsRequest
import dev.centraid.android.backup.LibraryRefs
import dev.centraid.core.CentraidCore
import dev.centraid.core.CoreOutcome
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException

/**
 * WHICH KNOWN CAMERA-ROLL PHOTOS THE LIBRARY POSITIVELY SAYS ARE GONE (#1219). MediaStore names no
 * deleted id, so after a change the shell asks the core for the refs it knows, a bounded page at a
 * time, and asks the library about each page. Only a ref the library answers without is reported
 * (`gone`), and only under FULL media access: a partial grant, a failed query or a failed page
 * reports nothing, never a guess.
 */
internal object RollDeletions {
    /**
     * What the library's state is called, or null where the platform cannot say. Every MediaProvider
     * transaction, deletes included, moves the generation; Android 10 and older have none, so they
     * are scanned at every launch.
     */
    fun libraryMarker(context: Context): String? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
        return runCatching {
            MediaStore.getExternalVolumeNames(context).sorted().joinToString(";") {
                "$it=${MediaStore.getVersion(context, it)}:${MediaStore.getGeneration(context, it)}"
            }
        }.getOrNull()
    }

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

    fun hasFullAccess(context: Context): Boolean = hasFullAccess(Build.VERSION.SDK_INT) {
        context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED
    }

    suspend fun scan(context: Context, core: CentraidCore, start: String): Scan {
        fun fullAccess() = hasFullAccess(context)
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

/**
 * When the deleted-photo scan runs. A scan that reached the end and whose answer the core accepted
 * saves, per vault, the library marker read BEFORE it began; an equal marker needs no scan.
 */
internal class RollScanGate(private val saved: SharedPreferences) {
    private data class Check(val change: Long, val forgotten: Long, val vault: String, val marker: String?, val next: String)

    private val changes = AtomicLong(1)
    private val forgotten = AtomicLong(0)
    @Volatile private var checked: Pair<Long, String>? = null
    private val progress = AtomicReference<Check>()
    private val pending = ConcurrentHashMap<Long, Check>()

    fun changed() {
        changes.incrementAndGet()
    }

    /** The vault may now know a photo no finished scan asked about. */
    fun forget() {
        forgotten.incrementAndGet()
        if (saved.all.isNotEmpty()) saved.edit().clear().apply()
    }

    suspend fun gone(
        ask: Long,
        vault: String,
        fullAccess: Boolean,
        marker: () -> String?,
        scan: suspend (start: String) -> RollDeletions.Scan,
    ): List<String> {
        if (!fullAccess) {
            forget()
            checked = null
            progress.set(null)
            return emptyList()
        }
        val change = changes.get()
        if (checked == change to vault) return emptyList()
        val resumed = progress.get()?.takeIf { it.change == change && it.vault == vault && it.next.isNotEmpty() }
        val epoch = resumed?.forgotten ?: forgotten.get()
        val mark = if (resumed != null) resumed.marker else marker()
        if (resumed == null && mark != null && vault.isNotEmpty() && saved.getString(vault, null) == mark) {
            checked = change to vault
            return emptyList()
        }
        val scanned = scan(resumed?.next.orEmpty())
        val next = scanned.next
        if (next == null || change != changes.get()) return emptyList()
        if (pending.size >= 64) pending.clear()
        pending[ask] = Check(change, epoch, vault, mark, next)
        return scanned.gone
    }

    /** The core took the answer to [ask]; true when the scan has pages left. */
    fun accepted(ask: Long, granted: Boolean): Boolean {
        val check = pending.remove(ask) ?: return false
        if (!granted || changes.get() != check.change) return false
        progress.set(check)
        if (check.next.isNotEmpty()) return true
        checked = check.change to check.vault
        if (check.marker != null && check.vault.isNotEmpty() && forgotten.get() == check.forgotten) {
            saved.edit().putString(check.vault, check.marker).apply()
        }
        return false
    }

    companion object {
        const val FILE = "roll-deletion-scan"
    }
}
