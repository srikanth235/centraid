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
            val pairedRoles = JSONArray().put(
                JSONObject()
                    .put("role", "original")
                    .put("os_ref", asset.ref)
                    .put("media_type", mediaType)
                    .put("size_hint", asset.byteSize),
            )
            if (asset.hasMotion) {
                val motionRole = JSONObject()
                    .put("role", "motion")
                    .put("os_ref", asset.ref)
                    .put("media_type", "video/mp4")
                if (asset.motionByteSize > 0L) motionRole.put("size_hint", asset.motionByteSize)
                pairedRoles.put(motionRole)
            }
            if (!asset.companionRef.isNullOrBlank()) {
                pairedRoles.put(
                    JSONObject()
                        .put("role", "companion")
                        .put("os_ref", asset.companionRef)
                        .put("media_type", asset.companionMediaType?.ifBlank { "image/x-adobe-dng" } ?: "image/x-adobe-dng")
                        .put("size_hint", asset.companionByteSize),
                )
            }
            val fields = JSONObject()
                .put("title", asset.title)
                .put("media_type", mediaType)
                .put("form", if (asset.video) "video" else "photo")
                .put("size_hint", asset.byteSize)
                .put("cloud_only", false)
                .put("paired_roles", pairedRoles)
                .put("taken_at", asset.capturedAt)
                .put("starred", asset.starred)
            if (asset.hasOffset || asset.offsetMinutes != 0) {
                fields.put("offset_min", asset.offsetMinutes)
            }
            if (asset.width > 0) fields.put("width", asset.width)
            if (asset.height > 0) fields.put("height", asset.height)
            if (asset.durationSeconds > 0.0) fields.put("duration_s", asset.durationSeconds)
            if (asset.latitude != null && asset.longitude != null) {
                fields.put("lat", asset.latitude).put("lon", asset.longitude)
            }
            if (!asset.burstId.isNullOrBlank()) fields.put("burst", asset.burstId)
            if (asset.albums.isNotEmpty()) fields.put("albums", JSONArray(asset.albums))
            if (asset.caption.isNotBlank()) fields.put("caption", asset.caption)
            if (asset.exif != null) fields.put("exif", asset.exif)
            if (asset.hasMotion && asset.motionDurationSeconds > 0.0) {
                fields.put("motion_duration_s", asset.motionDurationSeconds)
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
                .also { if (page.nextCursor.isNotEmpty()) it.put("cursor", page.nextCursor) })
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
