package dev.centraid.android.kit

import android.net.Uri
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
class FilesToReadTest {
    private val context = RuntimeEnvironment.getApplication()

    @Test
    fun aChosenFileIsCopiedForTheCoreWithoutEnteringTheStoreAndNotLeftBehind() = runBlocking {
        val uri = Uri.parse("content://made.up/passwords.csv")
        shadowOf(context.contentResolver).registerInputStream(uri, "name,url\n".byteInputStream())

        val picked = copiesToRead(context, listOf(uri)).picked!!.items.single()

        assertEquals("name,url\n", File(picked.path).readText())
        assertNull(picked.stage_handle)
        assertTrue(picked.path.startsWith(context.cacheDir.path))
        FilesToRead.removeAbandoned(context)
        assertFalse(File(picked.path).exists())
    }

    @Test
    fun nothingChosenIsACancelAndAFailedCopyLeavesNothing() = runBlocking {
        assertTrue(copiesToRead(context, emptyList()).failed!!.cancelled)
        val uri = Uri.parse("content://made.up/broken.csv")
        shadowOf(context.contentResolver).registerInputStream(uri, object : java.io.InputStream() {
            override fun read(): Int = throw java.io.IOException("made up")
        })

        assertEquals(EffectReason.UNREADABLE, copiesToRead(context, listOf(uri)).failed!!.reason)
        assertTrue(File(context.cacheDir, "files-to-read").listFiles().orEmpty().isEmpty())
    }
}
