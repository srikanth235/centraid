package org.centraid.android.session

import android.net.Uri
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FolderConnectionTest {
    @Test
    fun historyUsesTheSelectedTreeIncludingTheProviderWithoutKeepingAReadableUri() {
        val first = Uri.parse("content://storage.example/tree/primary%3AWork%2FInvoices")
        val sameLabel = Uri.parse("content://storage.example/tree/secondary%3AWork%2FInvoices")
        val otherProvider = Uri.parse("content://other.example/tree/primary%3AWork%2FInvoices")
        val key = FollowFolderGrants.historyKey(first)
        assertEquals(key, FollowFolderGrants.historyKey(Uri.parse(first.toString())))
        assertNotEquals(key, FollowFolderGrants.historyKey(sameLabel))
        assertNotEquals(key, FollowFolderGrants.historyKey(otherProvider))
        assertFalse("Invoices" in key || "storage.example" in key || "/" in key)
    }

    @Test
    fun reconnectRotatesTheGrantAndRechoosingAnActiveTreeDoesNotDuplicateIt() {
        val other = "folder-other"
        val first = FollowFolderGrants.selection(emptySet(), setOf(other), null)
        assertNotEquals(other, first.ref)
        assertNull(first.previousRef)
        val second = FollowFolderGrants.selection(emptySet(), setOf(other), first.ref)
        assertEquals(first.ref, second.previousRef)
        assertNotEquals(first.ref, second.ref)
        val again = FollowFolderGrants.selection(setOf(second.ref), setOf(other, second.ref), first.ref)
        assertEquals(second.ref, again.ref)
        assertNull(again.previousRef)
        val index = UriGrantOwnershipIndex(java.io.File("unused"))
        val late = index.withoutOwner(mapOf("tree" to setOf(other, second.ref)), "tree", first.ref)
        assertFalse(late.revokeUri)
        assertEquals(setOf(other, second.ref), late.owners["tree"])
    }

    @Test
    fun anActiveOrMalformedReferenceIsNeverPassedAsRetired() {
        for (ref in listOf("folder-active", "folder-bad/path", "content://provider/tree/1", "")) {
            val picked = FollowFolderGrants.selection(setOf("folder-active"), emptySet(), ref)
            assertNull(picked.previousRef)
            assertNotEquals(ref, picked.ref)
        }
    }
}
