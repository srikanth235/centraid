package dev.centraid.android.session

import android.content.Context
import centraid.core.v1.LibraryStage
import centraid.core.v1.RollPage
import dev.centraid.core.CentraidCore
import dev.centraid.design.KitWords
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject

/** Reads one bounded MediaStore page and streams each original through the core's Stage door. */
internal object CameraRollFollowReader {
    suspend fun read(
        context: Context,
        core: CentraidCore,
        cursor: String,
        gone: List<String> = emptyList(),
        retryRefs: List<String> = emptyList(),
    ): String {
        val state = decodeCursor(cursor)
        val records = ArrayList<Pair<RollAssetRecord, LibraryStageOutcome>>()
        val retry = state.deferredRefs.associateWith { "pending" }.toMutableMap()
        var pageBytes = 0L
        val needsRescan = state.rescan
        val page = LibraryRoll.page(context, state.scanCursor, PAGE_SIZE)
        val retryAssets = if (page.exhausted) LibraryRoll.assetsForRefs(context, retryRefs) else emptyList()
        if (page.exhausted) {
            val found = retryAssets.map { it.ref }.toSet()
            retryRefs.filterNot(found::contains).forEach { retry[it] = "access" }
        }
        var pageFull = false
        for (asset in retryAssets) {
            if (records.isNotEmpty() && asset.byteSize > MAX_PAGE_BYTES - pageBytes) {
                pageFull = true
                break
            }
            val stage = stageIfUsable(context, core, asset)
            if (stage == null) {
                retry[asset.ref] = "original.unavailable"
                continue
            }
            if (records.isNotEmpty() && stage.byteSize > MAX_PAGE_BYTES - pageBytes) {
                pageFull = true
                break
            }
            records += asset to stage
            pageBytes += stage.byteSize
            retry.remove(asset.ref)
        }

        var scanCursor = state.scanCursor
        val visitedAssets = retryAssets.map { it.ref }.toMutableSet()
        for (asset in page.assets) {
            if (pageFull) break
            if (!visitedAssets.add(asset.ref)) {
                scanCursor = asset.after
                continue
            }
            if (records.isNotEmpty() && asset.byteSize > MAX_PAGE_BYTES - pageBytes) {
                pageFull = true
                break
            }
            val stage = stageIfUsable(context, core, asset)
            if (stage != null && records.isNotEmpty() && stage.byteSize > MAX_PAGE_BYTES - pageBytes) {
                pageFull = true
                break
            }
            if (stage != null) {
                records += asset to stage
                pageBytes += stage.byteSize
                retry.remove(asset.ref)
                scanCursor = asset.after
                continue
            }
            retry[asset.ref] = "original.unavailable"
            scanCursor = asset.after
        }
        val progress = finishPage(scanCursor, page.nextCursor, page.exhausted, pageFull, emptyList(), needsRescan)
        val output = page.copy(nextCursor = progress.cursor, exhausted = progress.complete)
        return JSONObject(snapshotJson(output, records.map { it.second }, records.map { it.first }, progress.hasMore, gone))
            .put("retry", JSONObject(retry))
            .put("retry_scanned", page.exhausted)
            .toString()
    }

    internal data class PageEnd(val cursor: String, val hasMore: Boolean, val complete: Boolean)

    internal fun finishPage(
        lastRead: String,
        next: String,
        exhausted: Boolean,
        full: Boolean,
        deferred: Collection<String>,
        rescan: Boolean,
    ): PageEnd {
        val finished = exhausted && !full
        val scan = when {
            full -> lastRead
            finished && rescan -> ""
            else -> next
        }
        val cursor = encodeCursor(scan, deferred, rescan && !finished)
            ?: error("camera roll deferred cursor exceeded its bound")
        return PageEnd(cursor, !finished, finished && deferred.isEmpty() && !rescan)
    }

    private suspend fun stageIfUsable(
        context: Context,
        core: CentraidCore,
        asset: RollAssetRecord,
    ): LibraryStageOutcome? {
        val stage = try {
            LibraryRoll.stage(
                context,
                core,
                LibraryStage(ref = asset.ref, byte_size = asset.byteSize, changed_in_place = asset.changedInPlace),
            )
        } catch (cancelled: kotlinx.coroutines.CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            return null
        }
        if (!stage.ready || stage.contentHash.length != 64 || stage.byteSize < 0) return null
        if (!stage.mediaType.startsWith("image/") && !stage.mediaType.startsWith("video/")) return null
        return stage
    }

    internal fun boundedPage(page: RollPageResult, stagedCount: Int): RollPageResult =
        if (stagedCount < page.assets.size) {
            require(stagedCount > 0) { "A partial camera roll page must have at least one staged record" }
            val assets = page.assets.take(stagedCount)
            page.copy(assets = assets, nextCursor = assets.last().after, exhausted = false)
        } else {
            page
        }

    internal fun snapshotJson(
        page: RollPageResult,
        stages: List<LibraryStageOutcome>,
        assets: List<RollAssetRecord> = page.assets,
        hasMore: Boolean = !page.exhausted,
        gone: List<String> = emptyList(),
    ): String {
        require(stages.size == assets.size) { "Each camera roll row needs a staged original" }
        val records = JSONArray()
        assets.zip(stages).forEach { (asset, stage) ->
            val fields = JSONObject()
                .put("title", asset.title)
                .put("blob", stage.contentHash)
                .put("media_type", stage.mediaType)
            if (asset.width > 0) fields.put("width", asset.width)
            if (asset.height > 0) fields.put("height", asset.height)
            if (asset.durationSeconds > 0.0) fields.put("duration_s", asset.durationSeconds)
            fields.put("taken_at", asset.capturedAt)
            fields.put("offset_min", asset.offsetMinutes)
            if (asset.latitude != null && asset.longitude != null) {
                fields.put("lat", asset.latitude).put("lon", asset.longitude)
            }
            records.put(
                JSONObject()
                    .put("external_id", asset.ref)
                    .put("size", stage.byteSize)
                    .put("fields", fields),
            )
        }
        val origin = JSONObject()
            .put("ref", CAMERA_ROLL_REF)
            .put("label", CAMERA_ROLL_LABEL)
            .put("cursor", page.nextCursor)
        return JSONObject()
            .put("origin", origin)
            .put("records", records)
            .put("complete", page.exhausted)
            .put("has_more", hasMore)
            .also { if (gone.isNotEmpty()) it.put("gone", JSONArray(gone)) }
            .toString()
    }

    internal data class CursorState(val scanCursor: String, val deferredRefs: List<String>, val rescan: Boolean = false)

    internal fun decodeCursor(cursor: String): CursorState {
        if (!cursor.startsWith(CURSOR_PREFIX)) return CursorState(cursor, emptyList())
        val encoded = cursor.removePrefix(CURSOR_PREFIX)
        val json = runCatching {
            String(Base64.decode(encoded, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING), Charsets.UTF_8)
        }.getOrElse { error("invalid camera roll cursor") }
        val value = runCatching { JSONObject(json) }.getOrElse { error("invalid camera roll cursor") }
        val refs = value.optJSONArray("deferred") ?: JSONArray()
        val deferred = (0 until refs.length()).map { refs.getString(it) }.distinct()
        require(deferred.size <= MAX_DEFERRED_ASSETS) { "camera roll deferred cursor exceeds its item bound" }
        require(deferred.all { dev.centraid.android.backup.LibraryRefs.row(it) != null }) {
            "camera roll deferred cursor contains an invalid asset reference"
        }
        return CursorState(value.optString("scan"), deferred, value.optBoolean("rescan"))
    }

    internal fun encodeCursor(scanCursor: String, deferredRefs: Collection<String>, rescan: Boolean = false): String? {
        if (deferredRefs.isEmpty() && !rescan) return scanCursor
        if (deferredRefs.size > MAX_DEFERRED_ASSETS) return null
        if (deferredRefs.any { dev.centraid.android.backup.LibraryRefs.row(it) == null }) return null
        val json = JSONObject()
            .put("scan", scanCursor)
            .put("rescan", rescan)
            .put("deferred", JSONArray().also { array -> deferredRefs.forEach(array::put) })
            .toString()
        val cursor = CURSOR_PREFIX + Base64.encodeToString(
            json.toByteArray(Charsets.UTF_8),
            Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING,
        )
        return cursor.takeIf { it.length <= MAX_CURSOR_CHARS }
    }

    private const val PAGE_SIZE = 64
    private const val MAX_PAGE_BYTES = 128L * 1024L * 1024L
    private const val MAX_DEFERRED_ASSETS = 32
    private const val MAX_CURSOR_CHARS = 4_096
    private const val CURSOR_PREFIX = "android-roll-v1:"
    private const val CAMERA_ROLL_REF = "camera-roll"
    private val CAMERA_ROLL_LABEL = KitWords.CAMERA_ROLL_LABEL
}
