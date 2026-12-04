package dev.centraid.android.session

import android.content.Context
import dev.centraid.design.KitWords
import org.json.JSONArray
import org.json.JSONObject

internal object CameraRollFollowReader {
    fun read(
        context: Context,
        cursor: String,
        gone: List<String> = emptyList(),
        limited: Boolean = false,
    ): String {
        return metadataSnapshot(LibraryRoll.page(context, cursor, PAGE_SIZE), limited, gone)
    }

    internal fun metadataSnapshot(page: RollPageResult, limited: Boolean, gone: List<String>): String = snapshotJson(
            if (limited && page.exhausted) page.copy(nextCursor = "", exhausted = false) else page,
            hasMore = !page.exhausted, gone = if (limited) emptyList() else gone,
        )

    internal fun snapshotJson(
        page: RollPageResult,
        hasMore: Boolean = !page.exhausted,
        gone: List<String> = emptyList(),
    ): String {
        require(page.assets.size <= PAGE_SIZE)
        val records = JSONArray()
        page.assets.forEach { asset ->
            val mediaType = asset.mediaType.ifEmpty { if (asset.video) "video/mp4" else "image/jpeg" }
            val fields = JSONObject()
                .put("title", asset.title)
                .put("media_type", mediaType)
                .put("form", if (asset.video) "video" else "image")
                .put("size_hint", asset.byteSize)
                .put("cloud_only", false)
                .put("paired_roles", JSONArray().put(JSONObject()
                    .put("role", "original")
                    .put("os_ref", asset.ref)
                    .put("media_type", mediaType)
                    .put("size_hint", asset.byteSize)))
                .put("taken_at", asset.capturedAt)
            if (asset.width > 0) fields.put("width", asset.width)
            if (asset.height > 0) fields.put("height", asset.height)
            if (asset.durationSeconds > 0.0) fields.put("duration_s", asset.durationSeconds)
            if (asset.latitude != null && asset.longitude != null) {
                fields.put("lat", asset.latitude).put("lon", asset.longitude)
            }
            records.put(JSONObject()
                .put("external_id", asset.ref)
                .put("version_token", asset.versionToken)
                .put("fields", fields))
        }
        return JSONObject()
            .put("origin", JSONObject()
                .put("ref", CAMERA_ROLL_REF)
                .put("label", KitWords.CAMERA_ROLL_LABEL)
                .put("cursor", page.nextCursor))
            .put("metadata_only", true)
            .put("records", records)
            .put("complete", page.exhausted)
            .put("has_more", hasMore)
            .also { if (gone.isNotEmpty()) it.put("gone", JSONArray(gone)) }
            .toString()
    }

    internal const val PAGE_SIZE = 500
    private const val CAMERA_ROLL_REF = "camera-roll"
}
