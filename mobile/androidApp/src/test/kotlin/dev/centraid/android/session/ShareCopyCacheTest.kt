package dev.centraid.android.session

import android.content.Context
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class ShareCopyCacheTest {
    @Test
    fun handedOffFilesSurviveUntilReturnThenStaleCopiesAreRemoved() {
        val context = RuntimeEnvironment.getApplication()
        val active = ShareCopyCache.create(context)
        ShareCopyCache.retain(active)
        val stale = ShareCopyCache.create(context)
        stale.resolve("temp.txt").writeText("old")

        ShareCopyCache.sweep(context)

        assertTrue(active.isDirectory)
        assertFalse(stale.exists())
        ShareCopyCache.sweep(context, clearRetained = true)
        assertFalse(active.exists())
    }

    @Test
    fun aPageTheCameraIsWritingOutlivesTheAppGoingBehindIt() {
        val context = RuntimeEnvironment.getApplication()
        val page = ShareCopyCache.captures(context).apply { mkdirs() }.resolve("scan-page.jpg")
        page.writeText("half written")

        ShareCopyCache.sweep(context)
        ShareCopyCache.sweep(context, clearRetained = true)

        assertTrue(page.isFile)
    }
}
