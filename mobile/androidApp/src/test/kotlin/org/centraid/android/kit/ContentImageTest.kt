package org.centraid.android.kit

import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.Modifier
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.getValue
import androidx.compose.foundation.layout.size
import androidx.activity.ComponentActivity
import org.robolectric.shadows.ShadowContentResolver
import org.robolectric.shadows.ShadowMediaMetadataRetriever
import org.robolectric.shadows.util.DataSource
import org.robolectric.annotation.GraphicsMode
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.CountDownLatch
import android.os.ParcelFileDescriptor
import android.os.CancellationSignal
import android.os.Bundle
import android.os.Build
import android.net.Uri
import android.media.ExifInterface
import android.media.MediaMetadataRetriever
import android.database.Cursor
import android.content.res.AssetFileDescriptor
import android.content.pm.ProviderInfo
import android.content.ContentValues
import android.content.ContentProvider
import android.content.ContentResolver
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Looper
import androidx.compose.ui.graphics.asImageBitmap
import java.io.File
import java.util.Base64
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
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
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun aReplacedLibraryPathDoesNotDisplayTheOldImageWhileTheNewOneIsUnavailable() {
        val cache = LibraryThumbnails()
        var path by mutableStateOf("content://media/external/images/media/1")
        val bitmap = Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).asImageBitmap()
        runBlocking { cache.load("same", path, 288) { bitmap } }
        compose.setContent {
            LibraryTile(cache, "same", path, 288, Modifier.size(40.dp).testTag("tile")) {
                kotlinx.coroutines.awaitCancellation()
            }
        }
        compose.onNodeWithTag("tile").assertExists()
        compose.runOnIdle { path = "content://media/external/images/media/2" }
        compose.onNodeWithTag("tile").assertDoesNotExist()
        cache.close()
    }

    @Test
    @Config(sdk = [29, 34])
    fun storedMovieUsesAScaledFrameAndCachesItsDurationWithThePicture() {
        val path = temporary.newFile("shared movie").path
        val source = DataSource.toDataSource(path)
        ShadowMediaMetadataRetriever.addMetadata(source, MediaMetadataRetriever.METADATA_KEY_DURATION, "3250")
        ShadowMediaMetadataRetriever.addScaledFrame(source, -1L, 360, 360, Bitmap.createBitmap(320, 180, Bitmap.Config.ARGB_8888))
        val poster = requireNotNull(decodeStoredPoster(path))
        assertEquals(320, poster.bitmap.width)
        assertEquals(180, poster.bitmap.height)
        assertEquals("0:03", poster.duration)
        val cache = ContentImageCache(320L * 180 * 4)
        val key = "room\u0000poster\u0000$path"
        cache.put(key, poster.bitmap, poster.duration)
        assertEquals(poster, cache.poster(key))
        cache.clearScope("room")
        assertNull(cache.poster(key))
        assertNull(decodeStoredPoster(temporary.newFile("unreadable").path))
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun vaultGridCropsTheCenterAndNeverReusesAnotherPathOrClosedScope() = runBlocking {
        val source = Bitmap.createBitmap(32, 16, Bitmap.Config.ARGB_8888)
        source.eraseColor(android.graphics.Color.RED)
        for (x in 8 until 24) for (y in 0 until 16) source.setPixel(x, y, android.graphics.Color.BLUE)
        val file = temporary.newFile("landscape.png")
        file.outputStream().use { source.compress(Bitmap.CompressFormat.PNG, 100, it) }
        val cache = LibraryThumbnails()
        val tile = requireNotNull(cache.load("photo", file.path, 32) { decodeVaultTile(file, 32) })
        assertEquals(16, tile.width)
        assertEquals(16, tile.height)
        val pixels = IntArray(256)
        tile.readPixels(pixels)
        assertTrue(pixels.all { it == android.graphics.Color.BLUE })
        assertSame(tile, cache.peek("photo", 32, file.path))
        assertNull(cache.peek("photo", 32, "elsewhere"))
        cache.close()
        assertNull(cache.peek("photo", 32, file.path))
        assertNull(decodeVaultTile(temporary.newFile("empty"), 32))
    }

    @Test
    fun cameraRollTilesCropBeforeScalingAndNeverStretchSmallFrames() {
        val wide = Bitmap.createBitmap(48, 24, Bitmap.Config.ARGB_8888)
        wide.eraseColor(android.graphics.Color.RED)
        for (x in 12 until 36) for (y in 0 until 24) wide.setPixel(x, y, android.graphics.Color.BLUE)
        val tile = squareTile(wide, 16)
        assertEquals(16, tile.width)
        assertEquals(16, tile.height)
        val pixels = IntArray(256)
        tile.readPixels(pixels)
        assertTrue(pixels.all { it == android.graphics.Color.BLUE })
        val tall = squareTile(Bitmap.createBitmap(12, 48, Bitmap.Config.ARGB_8888), 16)
        assertEquals(12, tall.width)
        assertEquals(12, tall.height)
    }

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
    fun cancellingAnInFlightThumbnailSignalsTheBlockedReader() = runBlocking {
        val started = CompletableDeferred<CancellationSignal>()
        val release = CountDownLatch(1)
        val request = launch(Dispatchers.IO) {
            cancellableThumbnail { signal ->
                started.complete(signal)
                release.await()
                signal.throwIfCanceled()
                null
            }
        }
        try {
            val signal = withTimeout(5_000) { started.await() }
            request.cancel()
            assertTrue(signal.isCanceled)
        } finally {
            release.countDown()
            request.cancelAndJoin()
        }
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
    fun aRenewedLibraryShowsTheOldBitmapUntilItsNewOneIsRead() = runBlocking {
        val first = LibraryThumbnails()
        val path = "content://media/external/images/media/42"
        val old = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888).asImageBitmap()
        val new = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888).asImageBitmap()
        first.load("photo", path, 288) { old }
        first.load("gone", path + "0", 288) { old }

        val second = first.renewed()
        assertNull(first.load("late", path + "1", 288) { new })
        assertSame(old, second.peek("photo", 288, path))
        assertSame(old, second.renewed().peek("photo", 288, path))
        second.reconcile("gone", null)
        assertNull(second.peek("gone", 288))

        val third = second.renewed()
        assertSame(new, third.load("photo", path, 288) { new })
        assertSame(new, third.peek("photo", 288, path))
        third.close()
        assertNull(third.peek("photo", 288))
    }

    @Test
    fun largeImagesAreSampledWithinTheBoundedDimension() {
        assertEquals(2, contentImageSampleSize(4000, 3000))
        assertEquals(8, contentImageSampleSize(9000, 6000))
        assertEquals(1, contentImageSampleSize(1500, 1200))
        assertEquals(64, contentImageSampleSize(4000, 3000, maxDimension = 68))
    }

    @Test
    @Config(sdk = [27, 28, 34])
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun aFullScreenPhotoIsDecodedFromItsOriginalAndATileFromItsThumbnail() {
        val provider = register()
        provider.original = picture(1200, 800)
        provider.thumbnail = picture(24, 16)
        val resolver = RuntimeEnvironment.getApplication().contentResolver
        val full = requireNotNull(mediaImage(resolver, IMAGE, 600))
        assertEquals(600 to 400, full.width to full.height)
        if (Build.VERSION.SDK_INT >= 29) {
            assertEquals(24, requireNotNull(mediaImage(resolver, IMAGE, TILE_IMAGE_MAX_DIMENSION)).width)
            assertEquals(24, requireNotNull(mediaImage(resolver, VIDEO, 2048)).width)
            provider.original = temporary.newFile().apply { writeText("not a picture") }
            assertEquals(24, requireNotNull(mediaImage(resolver, IMAGE, 2048)).width)
        }
        assertNull(mediaImage(resolver, "content://media/external/file/17", 2048))
    }

    @Test
    @Config(sdk = [27])
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun anOriginalIsTurnedUprightBeforeImageDecoderExists() {
        val provider = register()
        provider.original = picture(1200, 800, Bitmap.CompressFormat.JPEG).also { file ->
            ExifInterface(file.absolutePath).apply {
                setAttribute(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_ROTATE_90.toString())
                saveAttributes()
            }
        }
        val upright = requireNotNull(mediaImage(RuntimeEnvironment.getApplication().contentResolver, IMAGE, 2048))
        assertEquals(800 to 1200, upright.width to upright.height)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun aNewRevisionReadsTheSameAddressAgainWithoutBlankingIt() {
        val provider = register()
        provider.original = picture(1200, 800)
        var revision by mutableStateOf(0)
        compose.setContent { ContentImage(IMAGE, Modifier.size(50.dp).testTag("open"), revision = revision) }
        compose.waitUntil { compose.onAllNodesWithTag("open").fetchSemanticsNodes().isNotEmpty() }
        val release = CountDownLatch(1)
        provider.hold = release
        val before = provider.originalReads.get()
        compose.runOnIdle { revision = 1 }
        try {
            compose.waitUntil(10_000) {
                shadowOf(Looper.getMainLooper()).idle()
                provider.originalReads.get() > before
            }
            compose.onNodeWithTag("open").assertExists()
        } finally {
            release.countDown()
        }
    }

    private fun picture(width: Int, height: Int, format: Bitmap.CompressFormat = Bitmap.CompressFormat.PNG): File =
        temporary.newFile().also { file ->
            file.outputStream().use { Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).compress(format, 90, it) }
        }

    private fun register() = PictureProvider().also {
        it.attachInfo(RuntimeEnvironment.getApplication(), ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", it)
    }

    private companion object {
        const val IMAGE = "content://media/external/images/media/17"
        const val VIDEO = "content://media/external/video/media/17"
    }
}

internal class PictureProvider : ContentProvider() {
    @Volatile var original: File? = null
    @Volatile var thumbnail: File? = null
    @Volatile var hold: CountDownLatch? = null
    val originalReads = AtomicInteger()

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        originalReads.incrementAndGet()
        hold?.await()
        return ParcelFileDescriptor.open(requireNotNull(original), ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun openTypedAssetFile(uri: Uri, mimeTypeFilter: String, opts: Bundle?): AssetFileDescriptor? {
        if (opts?.containsKey(ContentResolver.EXTRA_SIZE) != true) return super.openTypedAssetFile(uri, mimeTypeFilter, opts)
        return AssetFileDescriptor(
            ParcelFileDescriptor.open(requireNotNull(thumbnail), ParcelFileDescriptor.MODE_READ_ONLY),
            0,
            AssetFileDescriptor.UNKNOWN_LENGTH,
        )
    }

    override fun onCreate() = true
    override fun getType(uri: Uri) = "image/png"
    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 0
}
