package dev.centraid.android.session

import android.content.ContentUris
import android.content.ContentValues
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.centraid.android.backup.LibraryRefs
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * THE PHOTO-DELETE CHECK ON A REAL MEDIASTORE (#1219): a photo this app puts in the library is
 * present, and once it is deleted the library positively lacks it, which is the only evidence
 * `RollDeletions` reports. The system's own delete confirmation is a dialog a headless run cannot
 * answer, so the app deletes its own row here.
 */
@RunWith(AndroidJUnit4::class)
class RollDeletionsEmulatorTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private fun insertImage(name: String): Long {
        val values = ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME, name)
            put(MediaStore.Images.Media.MIME_TYPE, "image/png")
        }
        val uri = requireNotNull(context.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values))
        context.contentResolver.openOutputStream(uri)!!.use { it.write(byteArrayOf(1, 2, 3)) }
        return ContentUris.parseId(uri)
    }

    @Test
    fun aDeletedPhotoIsPositivelyAbsentAndAKeptOneIsNot() = runBlocking {
        val kept = LibraryRefs.of(false, insertImage("kept-${System.nanoTime()}.png"))
        val doomedId = insertImage("doomed-${System.nanoTime()}.png")
        val doomed = LibraryRefs.of(false, doomedId)
        assertEquals(setOf(kept, doomed), RollDeletions.presentIn(context, listOf(kept, doomed)))

        val removed = context.contentResolver.delete(
            ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, doomedId),
            null,
            null,
        )
        assertEquals(1, removed)

        val gone = RollDeletions.absent(
            fullAccess = true,
            known = { after -> if (after.isEmpty()) listOf(kept, doomed) to "" else null },
            present = { refs -> RollDeletions.presentIn(context, refs) },
        )
        assertEquals(listOf(doomed), gone)
        assertTrue(RollDeletions.presentIn(context, listOf(kept)).contains(kept))
    }
}
