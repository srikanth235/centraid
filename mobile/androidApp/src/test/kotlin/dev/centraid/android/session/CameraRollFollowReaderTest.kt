package dev.centraid.android.session

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CameraRollFollowReaderTest {
    private fun asset(id: Int, size: Long = 1_073_741_824) = RollAssetRecord(
        after = "after-$id", video = true, byteSize = size, title = "trip.mp4",
        capturedAt = "2025-07-01T10:00:00Z", offsetMinutes = 0, captureGroup = "",
        changedInPlace = false, ref = "video:$id", width = 1920, height = 1080,
        durationSeconds = 4.5, latitude = null, longitude = null,
        mediaType = "video/mp4", versionToken = "volume:31:$size",
    )

    @Test
    fun metadataPageCarriesVersionAndLocatorWithoutAnOriginalHash() {
        val page = RollPageResult(listOf(asset(42)), "generation-next", exhausted = false)
        val json = JSONObject(CameraRollFollowReader.snapshotJson(page))

        assertTrue(json.getBoolean("metadata_only"))
        assertEquals("camera-roll", json.getJSONObject("origin").getString("ref"))
        assertEquals("generation-next", json.getJSONObject("origin").getString("cursor"))
        assertFalse(json.getBoolean("complete"))
        val record = json.getJSONArray("records").getJSONObject(0)
        assertEquals("video:42", record.getString("external_id"))
        assertEquals("volume:31:1073741824", record.getString("version_token"))
        val fields = record.getJSONObject("fields")
        assertFalse(fields.has("blob"))
        assertEquals(1_073_741_824, fields.getLong("size_hint"))
        assertEquals("video/mp4", fields.getString("media_type"))
        assertEquals("video:42", fields.getJSONArray("paired_roles").getJSONObject(0).getString("os_ref"))
    }

    @Test
    fun fiveHundredLargeFilesUseOneMetadataPageWithNoByteCap() {
        val assets = (1..500).map { asset(it) }
        val json = JSONObject(CameraRollFollowReader.snapshotJson(RollPageResult(assets, "next", exhausted = false)))

        assertEquals(500, json.getJSONArray("records").length())
        assertEquals("video:500", json.getJSONArray("records").getJSONObject(499).getString("external_id"))
        assertTrue(json.getBoolean("has_more"))
    }

    @Test
    fun ninetyThousandRowsKeepEveryMetadataPageBounded() {
        var rows = 0
        var pages = 0
        (1..90_000).chunked(CameraRollFollowReader.PAGE_SIZE).forEach { ids ->
            val end = ids.last() == 90_000
            val json = JSONObject(CameraRollFollowReader.snapshotJson(RollPageResult(ids.map { asset(it) }, "next", end)))
            rows += json.getJSONArray("records").length()
            pages += 1
            assertEquals(!end, json.getBoolean("has_more"))
        }
        assertEquals(90_000, rows)
        assertEquals(180, pages)
    }

    @Test
    fun aLimitedGrantNeverProvesDeletionAndRestartsDiscoveryAfterItsLastPage() {
        val page = RollPageResult(listOf(asset(1)), "high-generation", exhausted = true)
        val limited = JSONObject(CameraRollFollowReader.metadataSnapshot(page, limited = true, gone = listOf("video:2")))
        assertFalse(limited.getBoolean("complete"))
        assertFalse(limited.getBoolean("has_more"))
        assertFalse(limited.has("gone"))
        assertEquals("", limited.getJSONObject("origin").getString("cursor"))
        assertEquals(1, limited.getJSONArray("records").length())
    }

    @Test
    fun anEmptyTraversalOnlyCarriesExplicitDeletionEvidence() {
        val page = RollPageResult(emptyList(), "after-empty", exhausted = true)
        val full = JSONObject(CameraRollFollowReader.snapshotJson(page))
        val removed = JSONObject(CameraRollFollowReader.snapshotJson(page, gone = listOf("image:9")))
        assertTrue(full.getBoolean("complete"))
        assertFalse(full.has("gone"))
        assertEquals("image:9", removed.getJSONArray("gone").getString(0))
    }

    @Test
    fun stillPhotosReportFormAsPhoto() {
        val still = RollAssetRecord(
            after = "after-1", video = false, byteSize = 2048, title = "sunset.jpg",
            capturedAt = "2025-07-01T10:00:00Z", offsetMinutes = 0, captureGroup = "",
            changedInPlace = false, ref = "image:1", width = 4032, height = 3024,
            durationSeconds = 0.0, latitude = null, longitude = null,
            mediaType = "image/jpeg", versionToken = "volume:31:2048",
        )
        val json = JSONObject(CameraRollFollowReader.snapshotJson(RollPageResult(listOf(still), "next", exhausted = true)))
        val fields = json.getJSONArray("records").getJSONObject(0).getJSONObject("fields")
        assertEquals("photo", fields.getString("form"))
    }

    @Test
    fun motionPhotoAndCompanionEmitStage2MetadataFields() {
        val shot = RollAssetRecord(
            after = "after-2", video = false, byteSize = 4096, title = "IMG_001_BURST01.JPG",
            capturedAt = "2025-07-01T10:00:00Z", offsetMinutes = 330, captureGroup = "burst-group",
            changedInPlace = false, ref = "image:10", width = 4032, height = 3024,
            durationSeconds = 0.0, latitude = null, longitude = null,
            mediaType = "image/jpeg", versionToken = "volume:31:4096",
            starred = true, albums = listOf("Favorites", "Trips"), caption = "Sunset ridge",
            burstId = "IMG_001_BURST01", exif = JSONObject().put("Make", "Google"),
            hasMotion = true, motionByteSize = 1024, motionDurationSeconds = 2.4,
            companionRef = "image:11", companionByteSize = 16_384, hasOffset = true,
        )
        val json = JSONObject(CameraRollFollowReader.snapshotJson(RollPageResult(listOf(shot), "next", exhausted = true)))
        val fields = json.getJSONArray("records").getJSONObject(0).getJSONObject("fields")
        assertEquals(330, fields.getInt("offset_min"))
        assertTrue(fields.getBoolean("starred"))
        assertEquals("Sunset ridge", fields.getString("caption"))
        assertEquals("IMG_001_BURST01", fields.getString("burst"))
        assertEquals("Google", fields.getJSONObject("exif").getString("Make"))
        assertEquals(2.4, fields.getDouble("motion_duration_s"), 0.001)
        assertEquals(listOf("Favorites", "Trips"), (0 until fields.getJSONArray("albums").length()).map { fields.getJSONArray("albums").getString(it) })
        val roles = fields.getJSONArray("paired_roles")
        assertEquals(3, roles.length())
        assertEquals("original", roles.getJSONObject(0).getString("role"))
        assertEquals("motion", roles.getJSONObject(1).getString("role"))
        assertEquals("companion", roles.getJSONObject(2).getString("role"))
        assertEquals("image:11", roles.getJSONObject(2).getString("os_ref"))
    }
}
