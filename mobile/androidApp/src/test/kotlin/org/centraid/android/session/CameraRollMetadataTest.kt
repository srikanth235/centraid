package org.centraid.android.session

import android.content.ContentProvider
import android.content.ContentResolver
import android.content.ContentValues
import android.content.res.AssetFileDescriptor
import android.graphics.Bitmap
import androidx.compose.ui.graphics.asImageBitmap
import org.centraid.android.kit.LibraryThumbnails
import org.centraid.android.kit.mediaThumbnail
import kotlinx.coroutines.runBlocking
import java.io.File
import org.junit.Assert.assertNull
import android.content.pm.ProviderInfo
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowContentResolver
import org.robolectric.shadows.ShadowMediaStore

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CameraRollMetadataTest {
    @Test
    fun discoveryReadsOnlyFiveHundredMetadataRowsAndReplaysConcurrentChanges() {
        val context = RuntimeEnvironment.getApplication()
        val provider = MetadataProvider()
        provider.attachInfo(context, ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", provider)
        provider.rows += (1L..501L).map { Row(it, 3) }

        val first = LibraryRoll.metadataPage(context, "", 500, "fixture", 7)
        assertEquals(500, first.assets.size)
        assertFalse(first.exhausted)
        provider.rows[0] = Row(1, 8)
        val second = LibraryRoll.metadataPage(context, first.nextCursor, 500, "fixture", 8)
        assertEquals(listOf("image:501"), second.assets.map { it.ref })
        assertTrue(second.exhausted)
        val changed = LibraryRoll.metadataPage(context, second.nextCursor, 500, "fixture", 8)
        assertEquals(listOf("image:1"), changed.assets.map { it.ref })
        assertTrue(changed.assets.single().versionToken.contains(":8:"))
        val caughtUp = LibraryRoll.metadataPage(context, changed.nextCursor, 500, "fixture", 8)
        assertTrue(caughtUp.assets.isEmpty())
        assertEquals(0, provider.fileOpens)
        assertEquals(listOf(501, 501, 501, 501), provider.limits)
        assertEquals(4, provider.queries)
    }

    @Test
    fun eachVolumeKeepsItsOwnGenerationAndSameIdsHaveDifferentLocators() {
        val context = RuntimeEnvironment.getApplication()
        val provider = MetadataProvider()
        provider.attachInfo(context, ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", provider)
        provider.byVolume["external_primary"] = mutableListOf(Row(42, 1_000))
        provider.byVolume["sdcard"] = mutableListOf(Row(42, 1))
        var snapshots = listOf(
            LibraryRoll.VolumeSnapshot("external_primary", "primary-v", 1_000),
            LibraryRoll.VolumeSnapshot("sdcard", "sd-v", 1),
        )
        val primary = LibraryRoll.metadataVolumesPage(context, "", 500, snapshots)
        assertFalse(primary.exhausted)
        val sd = LibraryRoll.metadataVolumesPage(context, primary.nextCursor, 500, snapshots)
        assertTrue(sd.exhausted)
        assertEquals("image:external_primary:42", primary.assets.single().ref)
        assertEquals("image:sdcard:42", sd.assets.single().ref)
        provider.byVolume["external_primary"]!![0] = Row(42, 1_001)
        provider.byVolume["sdcard"]!![0] = Row(42, 2)
        snapshots = listOf(
            LibraryRoll.VolumeSnapshot("external_primary", "primary-v", 1_001),
            LibraryRoll.VolumeSnapshot("sdcard", "sd-v", 2),
        )
        val changedPrimary = LibraryRoll.metadataVolumesPage(context, sd.nextCursor, 500, snapshots)
        val changedSd = LibraryRoll.metadataVolumesPage(context, changedPrimary.nextCursor, 500, snapshots)
        assertTrue(changedPrimary.assets.single().versionToken.contains(":1001:"))
        assertTrue(changedSd.assets.single().versionToken.contains(":2:"))
        assertEquals(0, provider.fileOpens)
        assertEquals(4, provider.queries)
    }

    @Test
    @Config(sdk = [24, 28, 29])
    fun newlyIndexedFileWithOldModificationDateIsDiscovered() {
        val context = RuntimeEnvironment.getApplication()
        val provider = MetadataProvider()
        provider.attachInfo(context, ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", provider)
        provider.rows += Row(1, 80)
        val first = LibraryRoll.metadataPage(context, "", 500, "fixture", 100)
        assertTrue(first.exhausted)
        provider.rows += Row(2, 70)
        val next = LibraryRoll.metadataPage(context, first.nextCursor, 500, "fixture", 110)
        assertEquals(listOf("image:2"), next.assets.map { it.ref })
    }

    @Test
    @Config(sdk = [24, 28, 29])
    fun legacyInsertionPagesAlsoRevisitTheBoundarySecondForEarlierEdits() {
        val context = RuntimeEnvironment.getApplication()
        val provider = MetadataProvider()
        provider.attachInfo(context, ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", provider)
        provider.rows += Row(1, 80)
        val first = LibraryRoll.metadataPage(context, "", 2, "fixture", 100)
        provider.rows += (2L..6L).map { Row(it, 70) }
        var page = LibraryRoll.metadataPage(context, first.nextCursor, 2, "fixture", 120)
        val inserted = page.assets.map { it.ref }.toMutableList()
        provider.rows[0] = Row(1, 120)
        while (!page.exhausted) {
            page = LibraryRoll.metadataPage(context, page.nextCursor, 2, "fixture", 120)
            inserted += page.assets.map { it.ref }
        }
        assertEquals((2..6).map { "image:$it" }, inserted)
        val boundary = LibraryRoll.metadataPage(context, page.nextCursor, 2, "fixture", 121)
        assertEquals(listOf("image:1"), boundary.assets.map { it.ref })
        val replay = LibraryRoll.metadataPage(context, boundary.nextCursor, 2, "fixture", 122)
        assertEquals(boundary.assets.single().versionToken, replay.assets.single().versionToken)
        val quiet = LibraryRoll.metadataPage(context, replay.nextCursor, 2, "fixture", 123)
        assertTrue(quiet.assets.isEmpty())
        assertEquals(0, provider.fileOpens)
        assertTrue(provider.limits.all { it == 3 })
    }

    @Test
    @Config(sdk = [29, 34])
    @org.robolectric.annotation.GraphicsMode(org.robolectric.annotation.GraphicsMode.Mode.NATIVE)
    fun libraryPreviewsReadBothMediaTypesWithoutOpeningOriginals() {
        val context = RuntimeEnvironment.getApplication()
        val provider = MetadataProvider()
        provider.attachInfo(context, ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", provider)
        val preview = File.createTempFile("preview", ".png", context.cacheDir)
        try {
            preview.outputStream().use {
                Bitmap.createBitmap(24, 16, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, it)
            }
            provider.preview = preview
            val cache = LibraryThumbnails()
            runBlocking {
                repeat(3) {
                    for (kind in listOf("images", "video")) {
                        val path = "content://media/external/$kind/media/17"
                        val image = requireNotNull(cache.load(kind, path, 128) {
                            mediaThumbnail(context.contentResolver, path, 128)?.asImageBitmap()
                        })
                        assertEquals(24, image.width)
                        assertEquals(16, image.height)
                    }
                }
            }
            cache.close()
            assertNull(mediaThumbnail(context.contentResolver, "content://media/external/file/17", 128))
            assertEquals(2, provider.previewReads)
            assertEquals(0, provider.fileOpens)
        } finally {
            preview.delete()
        }
    }

    @Test
    @Config(sdk = [27, 28])
    @org.robolectric.annotation.GraphicsMode(org.robolectric.annotation.GraphicsMode.Mode.NATIVE)
    fun legacyPortraitThumbnailsAreTurnedByTheStoredOrientation() {
        val context = RuntimeEnvironment.getApplication()
        val provider = MetadataProvider()
        provider.attachInfo(context, ProviderInfo().apply { authority = "media" })
        ShadowContentResolver.registerProviderInternal("media", provider)
        val path = "content://media/external/images/media/17"
        ShadowMediaStore.setStubBitmapForThumbnails(Bitmap.createBitmap(24, 16, Bitmap.Config.ARGB_8888))
        for ((degrees, size) in listOf(0 to (24 to 16), 90 to (16 to 24), 180 to (24 to 16), 270 to (16 to 24))) {
            provider.storedOrientation = degrees
            val bitmap = requireNotNull(mediaThumbnail(context.contentResolver, path, 128))
            assertEquals(size, bitmap.width to bitmap.height)
        }
    }

    private data class Row(val id: Long, val generation: Long)

    private class MetadataProvider : ContentProvider() {
        val rows = mutableListOf<Row>()
        val byVolume = mutableMapOf<String, MutableList<Row>>()
        var preview: File? = null
        var previewReads = 0
        var storedOrientation = 0
        override fun openTypedAssetFile(uri: Uri, mimeTypeFilter: String, opts: Bundle?): AssetFileDescriptor {
            previewReads++
            val fd = ParcelFileDescriptor.open(requireNotNull(preview), ParcelFileDescriptor.MODE_READ_ONLY)
            return AssetFileDescriptor(fd, 0, AssetFileDescriptor.UNKNOWN_LENGTH)
        }
        var fileOpens = 0
        var queries = 0
        val limits = mutableListOf<Int>()
        override fun onCreate() = true
        override fun getType(uri: Uri) = "image/heic"
        override fun insert(uri: Uri, values: ContentValues?): Uri? = null
        override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 0
        override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 0
        override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
            fileOpens += 1
            error("Metadata discovery must not open an original")
        }
        override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor =
            if (sortOrder == null) MatrixCursor(projection).apply { addRow(arrayOf<Any?>(storedOrientation)) } else query(uri, projection, Bundle().apply {
                putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, selectionArgs)
                putInt(ContentResolver.QUERY_ARG_LIMIT, requireNotNull(sortOrder).substringAfterLast("LIMIT ").toInt())
            }, null)
        override fun query(uri: Uri, projection: Array<out String>?, queryArgs: Bundle?, cancellationSignal: CancellationSignal?): Cursor {
            queries += 1
            val args = requireNotNull(queryArgs)
            val limit = args.getInt(ContentResolver.QUERY_ARG_LIMIT)
            limits += limit
            val marks = requireNotNull(args.getStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS)).map(String::toLong)
            val source = byVolume[uri.pathSegments.firstOrNull()] ?: rows
            val found = if (marks.size == 1) source.filter { it.id > marks[0] }.sortedBy { it.id }
            else if (android.os.Build.VERSION.SDK_INT < 30) source.filter { it.id > marks[0] && (it.id > marks[1] || (it.generation >= marks[2] && it.generation <= marks[3])) }.sortedBy { it.id }
            else source.filter { it.generation <= marks[0] && (it.generation > marks[1] || (it.generation == marks[2] && it.id > marks[3])) }
                .sortedWith(compareBy<Row> { it.generation }.thenBy { it.id })
            val cols = requireNotNull(projection)
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                require("description" !in cols) { "Invalid column description" }
            }
            return MatrixCursor(cols).apply {
                found.take(limit).forEach { row ->
                    val values = Array<Any?>(cols.size) { i ->
                        when (cols[i]) {
                            android.provider.MediaStore.Files.FileColumns._ID -> row.id
                            android.provider.MediaStore.Files.FileColumns.MEDIA_TYPE -> 1
                            android.provider.MediaStore.Files.FileColumns.SIZE -> 1_073_741_824L
                            android.provider.MediaStore.MediaColumns.DATE_TAKEN -> 1_700_000_000_000L
                            android.provider.MediaStore.MediaColumns.DATE_MODIFIED -> 1_700_000_000L
                            android.provider.MediaStore.MediaColumns.GENERATION_MODIFIED -> row.generation
                            android.provider.MediaStore.MediaColumns.WIDTH -> 1600
                            android.provider.MediaStore.MediaColumns.HEIGHT -> 1200
                            android.provider.MediaStore.Video.VideoColumns.DURATION -> 0L
                            android.provider.MediaStore.MediaColumns.DISPLAY_NAME -> "photo.heic"
                            android.provider.MediaStore.MediaColumns.MIME_TYPE -> "image/heic"
                            "bucket_display_name" -> "Camera"
                            "orientation" -> 0
                            "description" -> null
                            "is_favorite" -> 0
                            "xmp" -> null
                            "relative_path" -> "DCIM/Camera/"
                            else -> null
                        }
                    }
                    addRow(values)
                }
            }
        }
    }
}
