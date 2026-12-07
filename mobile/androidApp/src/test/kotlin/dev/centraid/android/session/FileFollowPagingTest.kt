package dev.centraid.android.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FileFollowPagingTest {
    @Test
    fun fileCursorRoundTripsContentPositionAndBoundedDeferredDebt() {
        val expected = FileImportCursor(
            fingerprint = "a".repeat(64),
            after = "Folder/next.pdf",
            deferred = listOf("Folder/cloud-only.pdf", "Folder/oversized.mov"),
            retryDeferred = true,
        )

        assertEquals(expected, FileFollowPaging.decode(FileFollowPaging.encode(expected)))
    }

    @Test
    fun corruptOversizedOrTraversalCursorsFailClosed() {
        assertThrows(IllegalArgumentException::class.java) { FileFollowPaging.decode("not-json") }
        assertThrows(IllegalArgumentException::class.java) {
            FileFollowPaging.decode("x".repeat(FileFollowPaging.MAX_CURSOR_BYTES + 1))
        }
        assertThrows(IllegalArgumentException::class.java) {
            FileFollowPaging.decode("é".repeat(FileFollowPaging.MAX_CURSOR_BYTES / 2 + 1))
        }
        assertThrows(IllegalArgumentException::class.java) {
            FileFollowPaging.encode(FileImportCursor(after = "../outside.pdf"))
        }
        assertThrows(IllegalArgumentException::class.java) {
            FileFollowPaging.encode(FileImportCursor(deferred = (0..FileFollowPaging.MAX_DEFERRED_IDS).map { "file-$it.pdf" }))
        }
    }

    @Test
    fun deletionProofCoversOnlyTheCoreSuppliedPageAfterACompleteWalk() {
        val sourcePage = listOf("a.pdf", "b.pdf", "c.pdf")
        val currentFiles = setOf("b.pdf", "d.pdf")

        assertEquals(listOf("a.pdf", "c.pdf"), FileFollowPaging.gonePage(sourcePage, currentFiles, walkComplete = true))
        assertTrue(FileFollowPaging.gonePage(sourcePage, currentFiles, walkComplete = false).isEmpty())
    }

    @Test
    fun oneMetadataWalkServesKnownIdAndContentPagesUntilImportFinishes() {
        val provider = FakeDocumentsProvider()
        val cache = BoundedWalkCache<String, FolderWalk>(
            maxEntries = 2,
            maxWeightBytes = 32L * 1024L,
            weightOf = FolderWalk::estimatedBytes,
        )

        // Two Core-owned source-ID proof pages and three content pages share one SAF metadata walk.
        repeat(5) {
            val walk = cache.getOrLoad("vault-ref/walk") { provider.walk() }
            assertEquals(140, walk.files.size)
            assertTrue(walk.complete)
            assertEquals("", walk.files.first { it.documentId == "root-0" }.folderPath)
            assertEquals("Nested", walk.files.first { it.documentId == "nested-70" }.folderPath)
        }
        assertEquals("each directory is queried once for proof plus content pages", 2, provider.queryCount)

        val finalVerification = provider.walk()
        assertEquals("the final cleanup check repeats one complete walk only", 4, provider.queryCount)
        assertEquals(cache.getOrLoad("vault-ref/walk") { error("final walk replaces cached metadata") }.fingerprint, finalVerification.fingerprint)

        cache.remove("vault-ref/walk") // final import verification retires this proof cache
        cache.getOrLoad("vault-ref/next-walk") { provider.walk() }
        assertEquals(6, provider.queryCount)
    }

    private class FakeDocumentsProvider {
        var queryCount = 0
        private val rows = mapOf(
            "root" to listOf(
                FolderDocument("nested", "Nested", android.provider.DocumentsContract.Document.MIME_TYPE_DIR, 0, 1),
            ) + (0 until 70).map { index ->
                FolderDocument("root-$index", "root-$index.pdf", "application/pdf", 10, index.toLong())
            },
            "nested" to (70 until 140).map { index ->
                FolderDocument("nested-$index", "nested-$index.pdf", "application/pdf", 10, index.toLong())
            },
        )

        fun walk(): FolderWalk = FileFollowPaging.walkMetadata("Folder", "root", ::children)

        private fun children(directoryId: String, consume: (FolderDocument) -> Boolean) {
            queryCount++
            for (row in rows[directoryId].orEmpty()) {
                if (!consume(row)) break
            }
        }
    }
}
