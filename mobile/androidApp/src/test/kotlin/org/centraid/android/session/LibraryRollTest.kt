package org.centraid.android.session

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import org.centraid.android.backup.LibraryDeletion
import java.io.ByteArrayInputStream
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class LibraryRollTest {
    @Test
    fun onlyACameraOriginalWithAMissingPreviewIsDrawnWithItsStage() {
        assertTrue(LibraryRoll.previewsOwed("origin:photo", "original", emptyList()))
        assertTrue(LibraryRoll.previewsOwed("origin:photo", "original", listOf("thumb")))
        assertFalse(LibraryRoll.previewsOwed("origin:photo", "original", listOf("thumb", "preview")))
        assertFalse(LibraryRoll.previewsOwed("origin:photo", "motion", emptyList()))
        assertFalse(LibraryRoll.previewsOwed("", "original", emptyList()))
    }

    @Test
    fun aPhotoIsLiveOnlyWhenAClipIsInsideItWhateverItsName() {
        val clip = "Camera:MotionPhoto=\"1\" Item:Semantic=\"MotionPhoto\" Item:Length=\"900\"".toByteArray()
        val unread = { error("the phone already said") }
        assertEquals(900L, LibraryRoll.motionOf(clip, "IMG_1.jpg", 5_000, unread)?.lengthBytes)
        assertEquals(null, LibraryRoll.motionOf(ByteArray(0), "PXL_1.MP.jpg", 5_000, unread))
        assertEquals(null, LibraryRoll.motionOf(clip, "PXL_1.MP.jpg", 900, unread))
        assertEquals(null, LibraryRoll.motionOf(null, "IMG_1.jpg", 5_000, unread))
        assertEquals(null, LibraryRoll.motionOf(null, "PXL_1.MP.jpg", 5_000) { null })
        assertEquals(700L, LibraryRoll.motionOf(null, "MVIMG_1.jpg", 5_000) { LibraryRoll.MotionXmpInfo(700) }?.lengthBytes)
    }

    @Test
    fun resumeProofReadsOnlyTheFirstAndBoundaryWindowsWithoutMovingTheStream() {
        val file = java.io.File.createTempFile("centraid-resume", ".bin")
        try {
            java.io.RandomAccessFile(file, "rw").use { source ->
                val offset = 4L * 1024 * 1024
                source.setLength(offset + 3)
                source.write(ByteArray(64 * 1024) { 1 })
                source.seek(offset - 64 * 1024)
                source.write(ByteArray(64 * 1024) { 2 })
                source.seek(11)
                val proof = requireNotNull(LibraryRoll.resumeProof(source.channel, offset))
                assertEquals(64 * 1024, proof.first.size)
                assertEquals(64 * 1024, proof.second.size)
                assertTrue(proof.first.toByteArray().all { it == 1.toByte() })
                assertTrue(proof.second.toByteArray().all { it == 2.toByte() })
                assertEquals(11, source.filePointer)
                assertEquals(null, LibraryRoll.resumeProof(source.channel, offset - 1))
            }
        } finally {
            file.delete()
        }
    }

    @Test
    fun freeSpaceDeleteRequiresTheExactBackedUpHashAndSize() {
        val hash = "ab".repeat(32)

        assertTrue(LibraryDeletion.unchanged(hash, 4096, hash, 4096))
        assertFalse(LibraryDeletion.unchanged(hash, 4096, "cd".repeat(32), 4096))
        assertFalse(LibraryDeletion.unchanged(hash, 4096, hash, 4095))
        assertFalse(LibraryDeletion.unchanged("bad", 4096, "bad", 4096))
    }

    @Test
    fun photoDeleteMismatchIsRejectedBeforePromptOrAbsenceReceipt() = runBlocking {
        val confirmations = mutableListOf<Int>()
        val absentChecks = mutableListOf<String>()
        val expected = LibraryDeletion.Observation("ab".repeat(32), 1024)

        val result = LibraryDeletion.deleteVerified(
            items = listOf("image:1", "image:2"),
            expected = { expected },
            observe = { item ->
                if (item == "image:2") LibraryDeletion.Observation("cd".repeat(32), 1024) else expected
            },
            confirm = { confirmations += 1; true },
            stillThere = { item -> absentChecks += item; false },
        )

        assertEquals(LibraryDeletion.VerifiedDelete.Changed, result)
        assertTrue(confirmations.isEmpty())
        assertTrue(absentChecks.isEmpty())
    }

    @Test
    fun photoDeleteCancellationAndPartialAbsenceReturnNoUnverifiedRefs() = runBlocking {
        val expected = LibraryDeletion.Observation("ab".repeat(32), 1024)
        var absenceQueries = 0
        val cancelled = LibraryDeletion.deleteVerified(
            items = listOf("image:1"),
            expected = { expected },
            observe = { expected },
            confirm = { false },
            stillThere = { absenceQueries += 1; false },
        )
        assertEquals(LibraryDeletion.VerifiedDelete.Cancelled, cancelled)
        assertEquals(0, absenceQueries)

        val partial = LibraryDeletion.deleteVerified(
            items = listOf("image:1", "image:2"),
            expected = { expected },
            observe = { expected },
            confirm = { true },
            stillThere = { it == "image:2" },
        )
        assertEquals(
            LibraryDeletion.VerifiedDelete.Deleted(listOf("image:1")),
            partial,
        )
    }

    @Test
    fun derivativeStageRefusalStopsAndIsReturnedAsFailure() = runBlocking {
        val attempted = mutableListOf<String>()
        val succeeded = LibraryRoll.derivatives(
            tiers = listOf("thumb", "preview"),
            render = { byteArrayOf(1, 2, 3) },
            stage = { tier, _ ->
                attempted += tier
                if (tier == "thumb") Stage.Outcome.Staged(centraid.core.v1.StageHandle())
                else Stage.Outcome.Refused("full")
            },
        )

        assertFalse(succeeded)
        assertEquals(listOf("thumb", "preview"), attempted)
    }

    @Test
    fun derivativeRenderFailureDoesNotClaimSuccessOrStage() = runBlocking {
        var stages = 0
        val succeeded = LibraryRoll.derivatives(
            tiers = listOf("thumb"),
            render = { null },
            stage = { _, _ -> stages += 1; Stage.Outcome.Staged(centraid.core.v1.StageHandle()) },
        )

        assertFalse(succeeded)
        assertEquals(0, stages)
    }

    private fun jpegSize(jpeg: ByteArray): Pair<Int, Int> {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeStream(ByteArrayInputStream(jpeg), null, bounds)
        return bounds.outWidth to bounds.outHeight
    }

    private fun tiersDrawnFrom(width: Int, height: Int): Triple<List<Int>, Pair<Int, Int>, Pair<Int, Int>> {
        val edges = mutableListOf<Int>()
        val render = LibraryRoll.tierRenderer(listOf("thumb", "preview")) { edge ->
            edges += edge
            val scale = minOf(1.0, edge.toDouble() / maxOf(width, height))
            Bitmap.createBitmap((width * scale).toInt(), (height * scale).toInt(), Bitmap.Config.ARGB_8888)
        }
        val thumb = jpegSize(render("thumb")!!)
        return Triple(edges, thumb, jpegSize(render("preview")!!))
    }

    @Test
    fun bothTiersComeFromOneDecodeAtTheirOwnSizesForWideAndTallPictures() {
        assertEquals(Triple(listOf(2048), 360 to 240, 2048 to 1365), tiersDrawnFrom(3000, 2000))
        assertEquals(Triple(listOf(2048), 36 to 360, 204 to 2048), tiersDrawnFrom(1000, 10000))
        assertEquals(Triple(listOf(2048), 360 to 36, 2048 to 204), tiersDrawnFrom(10000, 1000))
        assertEquals(Triple(listOf(2048), 360 to 270, 360 to 270), tiersDrawnFrom(360, 270))
    }

    @Test
    fun aPreviewThatIsMissingOrSmallerThanAThumbnailLeavesTheThumbnailItsOwnDecode() {
        for (preview in listOf<Bitmap?>(null, Bitmap.createBitmap(200, 100, Bitmap.Config.ARGB_8888))) {
            val edges = mutableListOf<Int>()
            val render = LibraryRoll.tierRenderer(listOf("thumb", "preview")) { edge ->
                edges += edge
                if (edge == 360) Bitmap.createBitmap(360, 180, Bitmap.Config.ARGB_8888) else preview
            }

            assertEquals(360 to 180, jpegSize(render("thumb")!!))
            assertEquals(preview == null, render("preview") == null)
            assertEquals(listOf(2048, 360), edges)
        }
    }

    @Test
    fun largeSourceBitmapIsDownscaledEncodedAndBothBitmapsReleased() {
        val original = Bitmap.createBitmap(3000, 2000, Bitmap.Config.ARGB_8888)

        val jpeg = LibraryRoll.encodeThumbnail(original, edge = 360)

        assertNotNull(jpeg)
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeStream(ByteArrayInputStream(jpeg), null, bounds)
        assertTrue(bounds.outWidth <= 360)
        assertTrue(bounds.outHeight <= 360)
        assertTrue(original.isRecycled)
    }

    @Test
    fun motionXmpAndBurstAndRawJpegCompanionsAreParsedCleanly() {
        val xmp = """
            <x:xmpmeta xmlns:GCamera="http://ns.google.com/photos/1.0/camera/">
              <rdf:RDF>
                <rdf:Description GCamera:MicroVideo="1" GCamera:MicroVideoOffset="12345" GCamera:MicroVideoPresentationTimestampUs="1500000" />
              </rdf:RDF>
            </x:xmpmeta>
        """.trimIndent().toByteArray(Charsets.UTF_8)
        val parsed = LibraryRoll.parseMotionXmp(xmp)
        assertNotNull(parsed)
        assertEquals(12345L, parsed!!.lengthBytes)
        assertEquals("the still's place in the clip, not its length", 1_500_000L, parsed.presentationTimestampUs)
        assertEquals("no length is invented from the still's timestamp", null, parsed.durationSeconds)
        val withDuration = LibraryRoll.parseMotionXmp(
            String(xmp, Charsets.UTF_8)
                .replace("/>", "GCamera:MotionDurationSeconds=\"1.5\" />")
                .toByteArray(Charsets.UTF_8),
        )
        assertEquals(1.5, withDuration?.durationSeconds ?: 0.0, 0.001)
        val still = java.io.File.createTempFile("motion", ".jpg")
        try {
            still.writeBytes(xmp + ByteArray(20_000 - xmp.size))
            java.io.RandomAccessFile(still, "r").use { file ->
                val range = LibraryRoll.motionRangeInChannel(file.channel)
                assertEquals(7655L, range?.startOffset)
                assertEquals(12345L, range?.length)
                assertEquals("the read leaves the channel where it was", 0L, file.channel.position())
            }
        } finally {
            still.delete()
        }

        assertEquals("20250701_100000", LibraryRoll.extractBurstId("20250701_100000_BURST003.jpg"))
        assertEquals("IMG_4242", LibraryRoll.extractBurstId("IMG_4242_BURST01.HEIC"))

        val jpeg = RollAssetRecord(
            after = "1", video = false, byteSize = 2000, title = "PXL_100.jpg",
            capturedAt = "2025-07-01T10:00:00Z", offsetMinutes = 0, captureGroup = "",
            changedInPlace = false, ref = "image:1", width = 4000, height = 3000,
            durationSeconds = 0.0, latitude = null, longitude = null,
            mediaType = "image/jpeg", versionToken = "v:1", relativePath = "DCIM/Camera/",
        )
        val dng = RollAssetRecord(
            after = "2", video = false, byteSize = 18_000, title = "PXL_100.dng",
            capturedAt = "2025-07-01T10:00:00Z", offsetMinutes = 0, captureGroup = "",
            changedInPlace = false, ref = "image:2", width = 4000, height = 3000,
            durationSeconds = 0.0, latitude = null, longitude = null,
            mediaType = "image/x-adobe-dng", versionToken = "v:2", relativePath = "DCIM/Camera/",
        )
        val paired = LibraryRoll.pairRawCompanions(listOf(dng, jpeg))
        assertEquals(1, paired.size)
        assertEquals("image:1", paired[0].ref)
        assertEquals("image:2", paired[0].companionRef)
        assertEquals(18_000L, paired[0].companionByteSize)
    }
}
