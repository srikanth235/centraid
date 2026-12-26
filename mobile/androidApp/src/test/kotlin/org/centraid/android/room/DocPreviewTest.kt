package org.centraid.android.room

import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class DocPreviewTest {
    @Test
    fun picturesNeverOpenThePdfCache() = runTest {
        var opened = false
        val preview = loadDocPreview("hash", "image/jpeg", {
            opened = true
            File(".")
        }) { "picture.jpg" }
        assertFalse(opened)
        assertEquals(DocPreview.Picture("picture.jpg"), preview)
    }

    @Test
    fun cancellingASuspendedFetchPublishesNothing() = runTest {
        var published = false
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            loadDocPreview("hash", "text/plain", { File(".") }) { awaitCancellation() }
            published = true
        }
        job.cancelAndJoin()
        assertFalse(published)
    }

    @Test
    fun aFailedFetchLeavesTheGlyph() = runTest {
        assertNull(loadDocPreview("hash", "text/plain", { File(".") }) { throw IOException() })
    }
}
