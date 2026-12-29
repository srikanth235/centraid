package org.centraid.android.session

import centraid.core.v1.ShellFolderCursor
import centraid.core.v1.ShellFolderReadPhase
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FileFollowPagingTest {
    private val walk = FolderWalk("Folder", emptyList(), "tree-one", complete = true, estimatedBytes = 64)
    private val importCursor = ShellFolderCursor(
        ref = "folder-a",
        walk_id = "walk-a",
        phase = ShellFolderReadPhase.SHELL_FOLDER_READ_PHASE_IMPORT,
    )

    @Test
    fun newlyPickedFolderSendsOnlyItsOwnEnrollmentFields() {
        val fresh = ShellFolderCursor(ref = "folder-b")
        val snapshot = FollowReaders.fileSnapshotEnvelope(
            fresh, walk, JSONArray(), "cursor", hasMore = false, walkComplete = true,
            verified = walk, previousRef = "prior-b",
        )
        assertEquals(setOf("origin", "records", "complete"), snapshot.keys().asSequence().toSet())
        assertTrue(snapshot.getBoolean("complete"))
        val origin = snapshot.getJSONObject("origin")
        assertEquals("folder-b", origin.getString("ref"))
        assertEquals("prior-b", origin.getString("previous_ref"))
        val first = FollowReaders.fileSnapshotEnvelope(
            fresh, walk, JSONArray(), "cursor", hasMore = true, walkComplete = true,
        )
        assertFalse(first.getBoolean("complete"))
        assertTrue(first.getBoolean("has_more"))
        assertFalse(first.getJSONObject("origin").has("previous_ref"))
    }

    @Test
    fun initialPageContinuesPast64FilesOnlyWhenItMakesProgress() {
        val entries = JSONArray((1..64).map { "file-$it.pdf" })
        val picked = ShellFolderCursor(ref = "folder-b")
        val page = FollowReaders.fileSnapshotEnvelope(
            picked, walk, entries, "after-64", hasMore = true, walkComplete = true, previousRef = "prior-b",
        )
        assertEquals(setOf("origin", "records", "complete", "has_more"), page.keys().asSequence().toSet())
        assertTrue(page.getBoolean("has_more"))
        assertFalse(page.getBoolean("complete"))
        assertEquals("after-64", page.getJSONObject("origin").getString("cursor"))
        assertEquals("prior-b", page.getJSONObject("origin").getString("previous_ref"))
        for (stalled in listOf("", "after-64")) {
            val stopped = FollowReaders.fileSnapshotEnvelope(
                picked.copy(cursor = "after-64"), walk, entries, stalled, hasMore = true, walkComplete = true,
            )
            assertFalse(stopped.has("has_more"))
            assertFalse(stopped.getBoolean("complete"))
        }
    }

    @Test
    fun onlyAStableFinalImportCanReportAllContentsRead() {
        val finalPage = FollowReaders.fileSnapshotEnvelope(
            importCursor, walk, JSONArray(), "end", hasMore = false, walkComplete = true,
            verified = walk, previousRef = "another-folder",
        )
        assertTrue(finalPage.getBoolean("complete"))
        assertTrue(finalPage.getBoolean("walk_complete"))
        assertEquals("walk-a", finalPage.getString("walk_id"))
        assertFalse(finalPage.getJSONObject("origin").has("previous_ref"))
        val more = FollowReaders.fileSnapshotEnvelope(
            importCursor, walk, JSONArray(), "next", hasMore = true, walkComplete = true,
        )
        assertFalse(more.getBoolean("complete"))
        assertTrue(more.getBoolean("has_more"))
        val deferred = FollowReaders.fileSnapshotEnvelope(
            importCursor, walk, JSONArray(), "retry", hasMore = false, walkComplete = false,
        )
        assertFalse(deferred.getBoolean("complete"))
        assertFalse(deferred.getBoolean("walk_complete"))
        val proof = FollowReaders.fileSnapshotEnvelope(
            importCursor.copy(phase = ShellFolderReadPhase.SHELL_FOLDER_READ_PHASE_PROVE_GONE),
            walk, JSONArray(), "proof", hasMore = false, walkComplete = true, gone = JSONArray().put("old.pdf"),
        )
        assertFalse(proof.getBoolean("complete"))
        assertTrue(proof.getBoolean("walk_complete"))
        assertEquals("old.pdf", proof.getJSONArray("gone").getString(0))
    }

    @Test
    fun changedOrIncompleteFinalWalkCannotPreserveACursorPastUnreadFiles() {
        for (verified in listOf(walk.copy(fingerprint = "tree-two"), walk.copy(complete = false))) {
            val page = FollowReaders.fileSnapshotEnvelope(
                importCursor, walk, JSONArray(), "end", hasMore = false, walkComplete = true, verified = verified,
            )
            assertFalse(page.getBoolean("complete"))
            assertFalse(page.getBoolean("walk_complete"))
            assertEquals("", page.getJSONObject("origin").getString("cursor"))
            assertEquals(verified.fingerprint, page.getString("walk_fingerprint"))
        }
    }

    @Test
    fun longPathsAndAllDeferredSlotsFitWithoutLosingTheRetryPosition() {
        val files = (0..FileFollowPaging.MAX_DEFERRED_IDS).map { i ->
            val name = ("資料/".repeat(40) + "é".repeat(250) + "-$i.pdf")
            FolderEntry(name, "id-$i", name.substringAfterLast('/'), "application/pdf", 0, 0)
        }.sortedBy(FolderEntry::externalId)
        val tree = walk.copy(fingerprint = "c".repeat(64), files = files)
        for (retry in listOf(true, false)) {
            val cursor = FileImportCursor(
                next = files.size,
                deferred = files.indices.toList().dropLast(1),
                retryDeferred = retry,
            )
            val token = FileFollowPaging.checkpoint(tree, cursor)
            assertTrue(token.toByteArray().size <= FileFollowPaging.MAX_CURSOR_BYTES)
            assertFalse(token.contains(".pdf"))
            assertEquals(cursor, FileFollowPaging.resume(tree, token))
            for (changed in listOf(
                tree.copy(fingerprint = "a".repeat(64)),
                tree.copy(files = files.drop(1)),
                tree.copy(complete = false),
            )) {
                assertEquals(FileImportCursor(), FileFollowPaging.resume(changed, token))
            }
        }
        assertThrows(IllegalArgumentException::class.java) {
            FileFollowPaging.checkpoint(tree, FileImportCursor(next = files.size, deferred = files.indices.toList()))
        }
    }

    @Test
    fun unreadablePositionsRestartAtTheFirstFileWithoutTrustingAnyDebt() {
        val files = (1..3).map { FolderEntry("$it.pdf", "$it", "$it.pdf", "application/pdf", 0, 0) }
        val tree = walk.copy(files = files)
        val cursor = FileImportCursor(next = 2, deferred = listOf(0))
        val valid = FileFollowPaging.checkpoint(tree, cursor)
        assertEquals(cursor, FileFollowPaging.resume(tree, valid))
        for (bad in listOf(
            "", "not-json", valid.dropLast(1),
            "x".repeat(FileFollowPaging.MAX_CURSOR_BYTES + 1),
            "é".repeat(FileFollowPaging.MAX_CURSOR_BYTES / 2 + 1),
            valid.replace("\"next\":2", "\"next\":4"),
            valid.replace("\"next\":2", "\"next\":1.7"),
            valid.replace("[0]", "[-1]"),
            valid.replace("[0]", "[2]"),
            valid.replace("[0]", "[0,0]"),
            valid.replace("[0]", "[\"../outside.pdf\"]"),
        )) {
            assertEquals(FileImportCursor(), FileFollowPaging.resume(tree, bad))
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
