package dev.centraid.android.screens

import android.content.Context
import android.graphics.Bitmap
import android.media.ExifInterface
import androidx.test.core.app.ApplicationProvider
import centraid.core.v1.ShellShareItem
import dev.centraid.android.kit.EffectReason
import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ShareCopyTest {
    @get:Rule
    val kept = TemporaryFolder()

    private val context: Context = ApplicationProvider.getApplicationContext()
    private lateinit var folder: File

    @Before
    fun aFolderToSendFrom() {
        folder = kept.newFolder("out")
    }

    private fun picture(located: Boolean): File {
        val file = kept.newFile()
        file.outputStream().use {
            Bitmap.createBitmap(24, 16, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it)
        }
        val about = ExifInterface(file.absolutePath)
        about.setAttribute(ExifInterface.TAG_DATETIME_ORIGINAL, TAKEN)
        if (located) {
            about.setAttribute(ExifInterface.TAG_GPS_LATITUDE, "12/1,30/1,0/1")
            about.setAttribute(ExifInterface.TAG_GPS_LATITUDE_REF, "N")
            about.setAttribute(ExifInterface.TAG_GPS_LONGITUDE, "77/1,15/1,0/1")
            about.setAttribute(ExifInterface.TAG_GPS_LONGITUDE_REF, "E")
        }
        about.saveAttributes()
        return file
    }

    private fun item(file: File, strip: Boolean) =
        ShellShareItem(name = "Harbour.jpg", media_type = "image/jpeg", path = file.path, strip_location = strip)

    @Test
    fun aPhotoLosesItsPlaceAndKeepsItsDay() {
        val source = picture(located = true)
        assertTrue(photoHasLocation(source))
        val sent = shareCopy(context, item(source, strip = true), folder)
        assertFalse(photoHasLocation(sent))
        assertEquals(TAKEN, ExifInterface(sent.absolutePath).getAttribute(ExifInterface.TAG_DATETIME_ORIGINAL))
        assertEquals("Harbour.jpg", sent.name)
        assertTrue("the original stays as it is", photoHasLocation(source))
    }

    @Test
    fun aPhotoSentWithItsPlaceIsTheOriginal() {
        val source = picture(located = true)
        val sent = shareCopy(context, item(source, strip = false), folder)
        assertArrayEquals(source.readBytes(), sent.readBytes())
    }

    @Test
    fun aPhotoWithNoPlaceGoesAsItIs() {
        val source = picture(located = false)
        val sent = shareCopy(context, item(source, strip = true), folder)
        assertArrayEquals(source.readBytes(), sent.readBytes())
    }

    @Test
    fun aPhotoThePhoneLibraryHoldsIsCopiedFromThere() {
        val source = picture(located = true)
        var asked = ""
        val sent = shareCopy(
            context,
            item(source, strip = true).copy(path = "", os_ref = "image:17"),
            folder,
        ) { ref, target ->
            asked = ref
            source.copyTo(target)
            true
        }
        assertEquals("image:17", asked)
        assertFalse(photoHasLocation(sent))
    }

    private fun withPacketPlace(source: File): File {
        val packet = "http://ns.adobe.com/xap/1.0/\u0000<x:xmpmeta><exif:GPSLatitude>12,30.0N</exif:GPSLatitude></x:xmpmeta>".toByteArray()
        val size = packet.size + 2
        val picture = source.readBytes()
        val head = byteArrayOf(-1, 0xE1.toByte(), (size shr 8).toByte(), size.toByte())
        source.writeBytes(picture.copyOfRange(0, 2) + head + packet + picture.copyOfRange(2, picture.size))
        return source
    }

    @Test
    @Config(sdk = [28])
    fun aPlaceInThePacketIsNeverSentUnasked() {
        val source = withPacketPlace(picture(located = false))
        assertTrue(photoHasLocation(source))
        val kept = assertThrows(ShareCopyFailed::class.java) { shareCopy(context, item(source, strip = true), folder) }
        assertEquals(EffectReason.LOCATION, kept.reason)
        assertArrayEquals(source.readBytes(), shareCopy(context, item(source, strip = false), folder).readBytes())
    }

    @Test
    @Config(sdk = [28])
    fun aPhotoWithNoPlaceStillGoesOnAnOlderPhone() {
        val source = picture(located = false)
        assertArrayEquals(source.readBytes(), shareCopy(context, item(source, strip = true), folder).readBytes())
    }

    @Test
    fun nothingIsSentWhenTheOriginalIsGone() {
        val gone = assertThrows(ShareCopyFailed::class.java) {
            shareCopy(context, item(File(kept.root, "gone.jpg"), strip = true), folder)
        }
        assertEquals(EffectReason.UNREADABLE, gone.reason)
    }

    private companion object {
        const val TAKEN = "2026:05:14 10:20:30"
    }
}
