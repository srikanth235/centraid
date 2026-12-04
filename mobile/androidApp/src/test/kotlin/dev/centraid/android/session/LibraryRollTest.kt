package dev.centraid.android.session

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import dev.centraid.android.backup.LibraryDeletion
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
}
