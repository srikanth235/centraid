package dev.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Looper
import androidx.compose.ui.graphics.asImageBitmap
import java.io.File
import java.util.Base64
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ContentImageTest {
    @get:Rule val temporary = TemporaryFolder()

    @Test
    fun contentImageDecoderRunsOffTheMainLooperAndReadsAValidImage() = runBlocking {
        val png = File(temporary.root, "tiny.png").apply {
            writeBytes(Base64.getDecoder().decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAX+XDSwAAAABJRU5ErkJggg=="))
        }
        var decodedOnMain = true
        val image = loadContentImage(png.absolutePath) { path ->
            decodedOnMain = Looper.myLooper() == Looper.getMainLooper()
            BitmapFactory.decodeFile(path)?.asImageBitmap()
        }

        assertNotNull("the source fixture is a valid decodable PNG", image)
        assertFalse("disk IO and bitmap decoding must not block Compose's main thread", decodedOnMain)
    }

    @Test
    fun decodedPhotoCacheEvictsLeastRecentlyUsedBitmapsAtItsByteLimit() {
        val cache = ContentImageCache(32)
        val first = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888).asImageBitmap()
        val second = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888).asImageBitmap()
        val third = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888).asImageBitmap()

        val scope = "vault:photo-room"
        fun key(name: String) = "$scope\u0000512\u0000/tmp/$name"
        cache[key("first")] = first
        cache[key("second")] = second
        assertSame(first, cache[key("first")])
        cache[key("third")] = third

        assertSame(first, cache[key("first")])
        assertNull(cache[key("second")])
        assertSame(third, cache[key("third")])
        assertEquals(32L, cache.sizeBytes)
        cache.clearPath(scope, "/tmp/third")
        assertEquals(16L, cache.sizeBytes)
        cache.clearScope(scope)
        assertEquals(0L, cache.sizeBytes)
    }

    @Test
    fun aLibraryReopenReusesTheBitmapUntilTheSourceOrSessionChanges() = runBlocking {
        val cache = LibraryThumbnails()
        val ref = "photo"
        val path = "content://media/external/images/media/42"
        val bitmap = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888).asImageBitmap()
        var reads = 0
        repeat(3) {
            assertSame(bitmap, cache.load(ref, path, 288) {
                reads++
                bitmap
            })
        }
        assertEquals(1, reads)
        assertSame(bitmap, cache.peek(ref, 288))
        assertNull(cache.peek(ref, 512))
        assertNull(cache.peek(ref, 288, path + "0"))
        assertNull(LibraryThumbnails().peek(ref, 288))
        cache.reconcile(ref, null)
        assertNull(cache.peek(ref, 288))
        assertSame(bitmap, cache.load(ref, path, 288) { bitmap })
        cache.close()
        assertNull(cache.peek(ref, 288))
        assertNull(cache.load(ref, path, 288) { bitmap })
        assertNull(cache.peek(ref, 288))
    }

    @Test
    fun largeImagesAreSampledWithinTheBoundedDimension() {
        assertEquals(2, contentImageSampleSize(4000, 3000))
        assertEquals(8, contentImageSampleSize(9000, 6000))
        assertEquals(1, contentImageSampleSize(1500, 1200))
        assertEquals(64, contentImageSampleSize(4000, 3000, maxDimension = 68))
    }
}
