package org.centraid.android.room

import org.junit.Assert.assertNull
import org.centraid.core.CoreFailure
import android.graphics.BitmapFactory
import centraid.core.v1.ContentRef
import centraid.core.v1.ContentSource
import centraid.core.v1.ContentUrl
import centraid.core.v1.ContentUrls
import centraid.core.v1.Envelope
import centraid.core.v1.Response
import org.centraid.core.CoreOutcome
import java.io.File
import java.util.Base64
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runCurrent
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
class RoomClientPhotoContentTest {
    @Test
    fun startingPlaybackDoesNotCancelTheViewerStrip() = runTest {
        val stripStarted = CompletableDeferred<Unit>()
        val releaseStrip = CompletableDeferred<Unit>()
        val clip = ContentUrl(
            content_id = "clip",
            source = ContentSource.CONTENT_SOURCE_OS_LIBRARY,
            media_type = "video/mp4",
            embeddable = true,
            os_ref = "video:22",
        )
        val still = clip.copy(content_id = "still", media_type = "image/jpeg", os_ref = "image:11")
        val client = RoomClient({ request ->
            if (request.request?.content_urls?.refs?.firstOrNull()?.picture == true) {
                stripStarted.complete(Unit)
                releaseStrip.await()
            }
            CoreOutcome.Answered(Envelope(response = Response(content_urls = ContentUrls(urls = listOf(still, clip)))))
        }, this)
        val scope = "viewer"
        client.activatePhotoResolutionScope(scope)
        val strip = async { client.resolvePhotoPaths(scope, listOf("still", "clip"), accepts = ::drawsPoster) }
        stripStarted.await()
        val playback = client.resolvePhotoVideoPath(scope, "clip")
        releaseStrip.complete(Unit)
        assertEquals("content://media/external/video/media/22", playback)
        assertEquals(
            mapOf("still" to "content://media/external/images/media/11", "clip" to playback),
            strip.await(),
        )
    }

    @Test
    fun onlyAnExplicitMoviePosterReadCanUseAnEmbeddableStoredClip() = runTest {
        val file = smallPng()
        val clip = ContentUrl(
            content_id = "movie",
            path = file.absolutePath,
            media_type = "video/mp4",
            embeddable = true,
            source = ContentSource.CONTENT_SOURCE_STORE,
        )
        val urls = listOf(clip, clip.copy(content_id = "blocked", embeddable = false))
        val client = RoomClient({
            CoreOutcome.Answered(Envelope(response = Response(content_urls = ContentUrls(urls = urls))))
        }, this)
        val scope = "movie-grid"
        val refs = listOf("movie", "blocked")
        val posters = mapOf("movie" to android.net.Uri.fromFile(file).toString())
        client.activatePhotoResolutionScope(scope)
        assertEquals(posters, client.resolveTilePaths(scope, refs))
        assertEquals(posters, client.resolvePhotoPaths(scope, refs, accepts = ::drawsPoster))
        assertTrue(client.resolvePhotoPaths(scope, refs).isEmpty())
        val playing = client.resolvePhotoPaths(scope, refs, accepts = { it.startsWith("video/") }, picture = false)
        assertEquals(mapOf("movie" to file.absolutePath), playing)
        file.delete()
    }

    @Test
    @Config(sdk = [29, 34])
    fun gridResolvesPhonePicturesAndVideoPostersOnlyForMatchingEmbeddableAssets() = runTest {
        fun item(id: String, type: String, ref: String, permitted: Boolean = true) = ContentUrl(
            content_id = id,
            source = ContentSource.CONTENT_SOURCE_OS_LIBRARY,
            media_type = type,
            embeddable = permitted,
            os_ref = ref,
        )
        val urls = listOf(
            item("photo", "image/jpeg", "image:11"),
            item("clip", "video/mp4", "video:22"),
            item("wrong", "image/jpeg", "video:99"),
            item("missing", "image/png", "content://other/43"),
            item("blocked", "image/jpeg", "image:44", false),
            item("unrequested", "image/jpeg", "image:50"),
        )
        val client = RoomClient({
            CoreOutcome.Answered(Envelope(response = Response(content_urls = ContentUrls(urls = urls))))
        }, this)
        val scope = "photos"
        client.activatePhotoResolutionScope(scope)
        val refs = urls.dropLast(1).map { it.content_id }
        val paths = mapOf(
            "photo" to "content://media/external/images/media/11",
            "clip" to "content://media/external/video/media/22",
        )
        assertEquals(paths, client.resolveTilePaths(scope, refs))
        assertEquals(paths, client.resolvePhotoPaths(scope, refs))
        assertEquals(mapOf("clip" to paths.getValue("clip")), client.resolvePhotoPaths(
            scope, refs, accepts = { it.startsWith("video/") }, picture = false, library = true,
        ))
    }

    @Test
    fun thePictureKeptInTheVaultIsDrawnWhenThePhonesLibraryDoesNotOpenThePhoto() = runTest {
        var open = true
        val client = RoomClient(
            {
                CoreOutcome.Answered(
                    Envelope(
                        response = Response(
                            content_urls = ContentUrls(
                                urls = listOf(
                                    ContentUrl(
                                        content_id = "photo",
                                        source = ContentSource.CONTENT_SOURCE_OS_LIBRARY,
                                        media_type = "image/jpeg",
                                        embeddable = true,
                                        os_ref = "image:11",
                                        kept_path = "/kept/preview",
                                    ),
                                ),
                            ),
                        ),
                    ),
                )
            },
            this,
            libraryOpens = { open },
        )
        client.activatePhotoResolutionScope("photos")
        val library = mapOf("photo" to "content://media/external/images/media/11")
        assertEquals(library, client.resolvePhotoPaths("photos", listOf("photo")))
        open = false
        assertEquals(mapOf("photo" to "/kept/preview"), client.resolvePhotoPaths("photos", listOf("photo")))
    }

    @Test
    fun aTileLookupThatWasNotAnsweredSaysSoAndAnAnsweredOneMayBeEmpty() = runTest {
        var failing = false
        val client = RoomClient({
            if (failing) {
                CoreOutcome.Failed(CoreFailure.VaultDamaged)
            } else {
                failing = true
                CoreOutcome.Answered(Envelope(response = Response(content_urls = ContentUrls())))
            }
        }, this)
        assertNull(client.resolveTilePaths("photos", listOf("one")))
        client.activatePhotoResolutionScope("photos")
        assertEquals(emptyMap<String, String>(), client.resolveTilePaths("photos", listOf("one")))
        assertNull(client.resolveTilePaths("photos", listOf("one")))
        assertEquals(emptyMap<String, String>(), client.resolvePhotoPaths("photos", listOf("one")))
    }

    @Test
    fun canvasKeepsSeededPhotoIdsOpaqueAndLeavesPathsAndUrisAlone() {
        assertTrue(shouldResolvePhotoReference("photo:seeded-front"))
        assertFalse(shouldResolvePhotoReference("/app/files/photo.png"))
        assertFalse(shouldResolvePhotoReference("file:///app/files/photo.png"))
        assertFalse(shouldResolvePhotoReference("content://media/external/images/17"))
    }

    @Test
    fun resolvesSeededPhotoOwnerAndHashOnlyWhenCoreAllowsAnExistingStoreImage() = runTest {
        val png = smallPng()
        val decoded = BitmapFactory.decodeFile(png.absolutePath)
        assertNotNull("positive resolver fixture must be a decodable PNG", decoded)
        decoded.recycle()
        var asked = emptyList<ContentRef>()
        val client = RoomClient({ request ->
            asked = request.request?.content_urls?.refs.orEmpty()
            CoreOutcome.Answered(
                Envelope(
                    response = Response(
                        content_urls = ContentUrls(
                            urls = listOf(
                                ContentUrl(
                                    content_id = "photo:seeded-front",
                                    path = png.absolutePath,
                                    media_type = "image/png",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                                ContentUrl(
                                    content_id = "hash-present",
                                    path = png.absolutePath,
                                    media_type = "image/jpeg",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                                ContentUrl(
                                    content_id = "missing-store",
                                    path = File(png.parentFile, "missing.png").absolutePath,
                                    media_type = "image/png",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                                ContentUrl(
                                    content_id = "os-library-only",
                                    media_type = "image/jpeg",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_OS_LIBRARY,
                                    os_ref = "asset:17",
                                ),
                                ContentUrl(
                                    content_id = "non-embeddable",
                                    path = png.absolutePath,
                                    media_type = "image/svg+xml",
                                    embeddable = false,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                                ContentUrl(
                                    content_id = "video-store",
                                    path = png.absolutePath,
                                    media_type = "video/mp4",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                                // Core must not be able to smuggle an unrelated result into this map.
                                ContentUrl(
                                    content_id = "not-requested",
                                    path = png.absolutePath,
                                    media_type = "image/png",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                            ),
                        ),
                    ),
                ),
            )
        }, this)
        val scope = "client-a:room-42:people/photos"
        client.activatePhotoResolutionScope(scope)

        val paths = client.resolvePhotoPaths(
            scope,
            listOf("photo:seeded-front", "hash-present", "missing-store", "os-library-only", "non-embeddable", "video-store"),
        )

        assertEquals(
            listOf("photo:seeded-front", "hash-present", "missing-store", "os-library-only", "non-embeddable", "video-store"),
            asked.map { it.content_id },
        )
        assertTrue(asked.all { it.owner_type == "photo" && it.owner_id == it.content_id && it.picture })
        assertEquals(
            mapOf("photo:seeded-front" to png.absolutePath, "hash-present" to png.absolutePath),
            paths,
        )
        png.delete()
    }

    @Test
    fun aDocumentsPdfResolvesForItsCardAndPageButNoOtherFileDoes() = runTest {
        val file = smallPng()
        val client = RoomClient({
            CoreOutcome.Answered(
                Envelope(
                    response = Response(
                        content_urls = ContentUrls(
                            urls = listOf(
                                ContentUrl(
                                    content_id = "doc-pdf",
                                    path = file.absolutePath,
                                    media_type = "application/pdf",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                                ContentUrl(
                                    content_id = "doc-sheet",
                                    path = file.absolutePath,
                                    media_type = "application/vnd.ms-excel",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                            ),
                        ),
                    ),
                ),
            )
        }, this)
        val scope = "client-a:room-7:docs"
        client.activatePhotoResolutionScope(scope)

        val paths = client.resolvePhotoPaths(scope, listOf("doc-pdf", "doc-sheet"))

        assertEquals(mapOf("doc-pdf" to file.absolutePath), paths)
        file.delete()
    }

    @Test
    fun contentUrlBatchesNeverExceedOneHundredRefs() = runTest {
        val batchSizes = mutableListOf<Int>()
        val client = RoomClient({ request ->
            batchSizes += request.request?.content_urls?.refs.orEmpty().size
            CoreOutcome.Answered(Envelope(response = Response(content_urls = ContentUrls())))
        }, this)
        val scope = "client-a:room-42:photos"
        client.activatePhotoResolutionScope(scope)

        client.resolvePhotoPaths(scope, (0..100).map { "photo:seeded-$it" })

        assertEquals(listOf(100, 1), batchSizes)
    }

    @Test
    fun disposingOneComposedRoomScopeDoesNotInvalidateAnother() = runTest {
        val png = smallPng()
        val client = RoomClient({ request ->
            val refs = request.request?.content_urls?.refs.orEmpty()
            CoreOutcome.Answered(
                Envelope(
                    response = Response(
                        content_urls = ContentUrls(
                            urls = refs.map { ref ->
                                ContentUrl(
                                    content_id = ref.content_id,
                                    path = png.absolutePath,
                                    media_type = "image/png",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                )
                            },
                        ),
                    ),
                ),
            )
        }, this)
        val visibleRoot = "client-a:instance-1:photos"
        val visibleStage = "client-a:instance-2:photos"
        client.activatePhotoResolutionScope(visibleRoot)
        client.activatePhotoResolutionScope(visibleStage)

        client.clearPhotoResolutionScope(visibleStage)
        val paths = client.resolvePhotoPaths(visibleRoot, listOf("photo:seeded-front"))

        assertEquals(mapOf("photo:seeded-front" to png.absolutePath), paths)
        png.delete()
    }

    @Test
    @OptIn(ExperimentalCoroutinesApi::class)
    fun lateOwnerLookupFromPreviousVaultScopeIsDiscarded() = runTest {
        val oldStarted = CompletableDeferred<Unit>()
        val oldResponse = CompletableDeferred<CoreOutcome<Envelope>>()
        val png = smallPng()
        val client = RoomClient({ request ->
            val ref = request.request?.content_urls?.refs?.singleOrNull()?.content_id
            if (ref == "old-photo") {
                oldStarted.complete(Unit)
                oldResponse.await()
            } else {
                CoreOutcome.Answered(
                    Envelope(
                        response = Response(
                            content_urls = ContentUrls(
                                urls = listOf(
                                    ContentUrl(
                                        content_id = "new-photo",
                                        path = png.absolutePath,
                                        media_type = "image/png",
                                        embeddable = true,
                                        source = ContentSource.CONTENT_SOURCE_STORE,
                                    ),
                                ),
                            ),
                        ),
                    ),
                )
            }
        }, this)
        val oldScope = "client-a:instance-1:vault-a/photos"
        val newScope = "client-a:instance-2:vault-b/photos"
        client.activatePhotoResolutionScope(oldScope)
        val old = async { client.resolvePhotoPaths(oldScope, listOf("old-photo")) }
        oldStarted.await()

        client.clearPhotoResolutionScope(oldScope)
        client.activatePhotoResolutionScope(newScope)
        val current = client.resolvePhotoPaths(newScope, listOf("new-photo"))
        oldResponse.complete(
            CoreOutcome.Answered(
                Envelope(
                    response = Response(
                        content_urls = ContentUrls(
                            urls = listOf(
                                ContentUrl(
                                    content_id = "old-photo",
                                    path = png.absolutePath,
                                    media_type = "image/png",
                                    embeddable = true,
                                    source = ContentSource.CONTENT_SOURCE_STORE,
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        )
        runCurrent()

        assertEquals(mapOf("new-photo" to png.absolutePath), current)
        assertTrue("late results from a switched room/vault are discarded", old.await().isEmpty())
        png.delete()
    }

    private fun smallPng(): File = File.createTempFile("centraid-photo", ".png").apply {
        writeBytes(Base64.getDecoder().decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAX+XDSwAAAABJRU5ErkJggg=="))
    }
}
