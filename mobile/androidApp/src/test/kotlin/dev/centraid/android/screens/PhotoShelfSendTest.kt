package dev.centraid.android.screens

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import androidx.core.content.FileProvider
import androidx.test.core.app.ApplicationProvider
import centraid.core.v1.ContentRef
import centraid.core.v1.ContentSource
import centraid.core.v1.ContentUrl
import centraid.core.v1.ContentUrls
import centraid.core.v1.ExportOriginals
import centraid.core.v1.OriginalsExported
import dev.centraid.android.backup.LibraryRefs
import dev.centraid.android.session.ShareCopyCache
import java.io.File
import java.util.Base64
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PhotoShelfSendTest {
    @Test
    fun cameraRollOnlySendUsesOwnerBoundOsLibraryCopyAndCleansScratch() = runTest {
        val context = ApplicationProvider.getApplicationContext<Context>()
        ShareCopyCache.sweep(context, clearRetained = true)
        val scratchRoot = File(context.cacheDir, "photo-original-scratch")
        scratchRoot.deleteRecursively()
        val imageBytes = Base64.getDecoder().decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAX+XDSwAAAABJRU5ErkJggg==",
        )
        val photoId = "camera-roll-photo-17"
        val expectedUri = Uri.withAppendedPath(
            MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
            "17",
        )
        var requested = emptyList<ContentRef>()
        var copiedFrom: Uri? = null
        var chooser: Intent? = null
        try {
            val result = performExportOriginalsResolved(
                context = context,
                export = ExportOriginals(
                    photo_ids = listOf(photoId),
                    mode = ExportOriginals.Mode.MODE_SEND,
                ),
                resolve = { refs ->
                    requested = refs
                    ContentUrls(
                        urls = listOf(
                            ContentUrl(
                                content_id = photoId,
                                media_type = "image/png",
                                source = ContentSource.CONTENT_SOURCE_OS_LIBRARY,
                                os_ref = LibraryRefs.of(video = false, id = 17),
                            ),
                        ),
                    )
                },
                copyLibrary = { uri, destination ->
                    copiedFrom = uri
                    destination.writeBytes(imageBytes)
                    true
                },
                launchChooser = { chooser = it },
            )
            val exported = result.originals_exported ?: error("Send did not return OriginalsExported")

            assertEquals(
                listOf(ContentRef(content_id = photoId, owner_type = "photo", owner_id = photoId)),
                requested,
            )
            assertEquals(expectedUri, copiedFrom)
            assertEquals(OriginalsExported.Status.STATUS_DONE, exported.status)
            assertEquals(1, exported.handed)
            assertEquals(0, exported.missing)
            assertTrue(
                "camera-roll scratch copies must be gone after the chooser is launched",
                scratchRoot.listFiles().isNullOrEmpty(),
            )

            val chooserIntent = chooser
            assertNotNull("Send must launch the platform chooser", chooserIntent)
            assertEquals(Intent.ACTION_CHOOSER, chooserIntent?.action)
            val send = chooserIntent?.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
            assertEquals(Intent.ACTION_SEND_MULTIPLE, send?.action)
            assertEquals("image/*", send?.type)
            val streams = send?.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
            assertEquals(1, streams.size)
            assertEquals("content", streams.single().scheme)
            val sharedCopy = FileProvider.getUriForFile(
                context,
                context.packageName + ".photocopies",
                File(context.cacheDir, "shared-copies").listFiles().orEmpty()
                    .single().listFiles().orEmpty().single(),
            )
            assertEquals(sharedCopy, streams.single())
            context.contentResolver.openInputStream(streams.single()).use { stream ->
                assertNotNull("the chooser URI must resolve to the sent copy", stream)
                assertTrue(stream!!.readBytes().isNotEmpty())
            }
            assertFalse("original MediaStore bytes are not sent directly", streams.single() == expectedUri)
        } finally {
            ShareCopyCache.sweep(context, clearRetained = true)
            scratchRoot.deleteRecursively()
        }
    }
}
