package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PhotoVideoSourceTest {
    @Test
    fun aVideoThePhoneLibraryHoldsPlaysFromItsMediaStoreUri() {
        assertEquals("content://media/external_primary/video/media/39", libraryVideoUri("video:external_primary:39"))
        assertEquals("content://media/external/video/media/7", libraryVideoUri("video:7"))
    }

    @Test
    fun anImageOrAGarbledReferenceIsNotAVideoSource() {
        assertNull(libraryVideoUri("image:external_primary:39"))
        assertNull(libraryVideoUri("not a ref"))
    }
}
