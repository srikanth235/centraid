package dev.centraid.android.session

import android.Manifest
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RollDeletionsTest {
    private val pages = mapOf(
        "" to (listOf("image:1", "image:2") to "image:2"),
        "image:2" to (listOf("video:3", "image:4") to ""),
    )

    private val known: suspend (String) -> Pair<List<String>, String>? = { after -> pages[after] }

    @Test
    fun aFailedProviderReadDoesNotCompleteTheDeletionWatermark() = kotlinx.coroutines.runBlocking {
        val failed = RollDeletions.scan(
            fullAccess = true,
            known = { listOf("image:1") to "" },
            present = { throw java.io.IOException("fixture read failure") },
        )
        assertFalse(failed.complete)
        assertTrue(failed.gone.isEmpty())
    }

    @Test
    fun onlyRefsTheLibraryPositivelyLacksAreReported() = runBlocking {
        val gone = RollDeletions.absent(true, known) { refs -> refs.filter { it != "image:2" && it != "video:3" }.toSet() }

        assertEquals(listOf("image:2", "video:3"), gone)
    }

    @Test
    fun partialMediaAccessReportsNothingAndNeverAsksTheLibrary() = runBlocking {
        var asked = false
        val gone = RollDeletions.absent(false, known) {
            asked = true
            emptySet()
        }

        assertTrue(gone.isEmpty())
        assertFalse(asked)
    }

    @Test
    fun aFailedQueryOrAFailedPageReportsNothingEvenAfterEarlierAbsences() = runBlocking {
        var page = 0
        val failing = RollDeletions.absent(true, known) { refs ->
            if (++page == 2) error("phone store query failed")
            emptySet<String>().also { refs.size }
        }
        assertTrue(failing.isEmpty())

        val unreadable = RollDeletions.absent(true, { after -> if (after.isEmpty()) pages[after] else null }) { emptySet() }
        assertTrue(unreadable.isEmpty())
    }

    @Test
    fun aLargeLibraryResumesAfterTheAcceptedBatch() = runBlocking {
        val refs = (1..605).map { "image:%03d".format(it) }
        val known: suspend (String) -> Pair<List<String>, String> = { after ->
            val page = refs.filter { it > after }.take(100)
            page to if (page.size < 100) "" else page.last()
        }
        val first = RollDeletions.scan(true, known, present = { it.toSet() })
        assertFalse(first.complete)
        assertEquals("image:500", first.next)
        val second = RollDeletions.scan(true, known,
            present = { it.filter { ref -> ref != "image:605" }.toSet() },
            start = requireNotNull(first.next))
        assertTrue(second.complete)
        assertEquals(listOf("image:605"), second.gone)
    }

    @Test
    fun fullAccessMeansTheWholeLibraryNotASelection() {
        val granted = setOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO)
        assertTrue(RollDeletions.hasFullAccess(34) { it in granted })
        assertFalse(RollDeletions.hasFullAccess(34) { it == Manifest.permission.READ_MEDIA_IMAGES })
        assertFalse(RollDeletions.hasFullAccess(34) { it == Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED })
        assertTrue(RollDeletions.hasFullAccess(32) { it == Manifest.permission.READ_EXTERNAL_STORAGE })
    }

    @Test
    fun theSnapshotCarriesTheGoneListOnlyWhenThereIsOne() {
        val page = RollPageResult(assets = emptyList(), nextCursor = "next", exhausted = true)
        val without = JSONObject(CameraRollFollowReader.snapshotJson(page))
        assertFalse(without.has("gone"))

        val with = JSONObject(CameraRollFollowReader.snapshotJson(page, gone = listOf("image:9")))
        assertEquals("image:9", with.getJSONArray("gone").getString(0))
    }
}
