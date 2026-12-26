package org.centraid.android.kit

import androidx.compose.ui.graphics.PathFillType
import org.centraid.design.CentraidCatalog
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class IconPathsTest {
    @Test
    fun catalogPathsAreReusedWithTheirOriginalFillRules() {
        for ((key, entries) in CentraidCatalog.icons) {
            val paths = iconPaths(key)
            assertSame(key, paths, iconPaths(key))
            assertEquals(key, entries.size, paths.size)
            entries.zip(paths).forEach { (entry, draw) ->
                assertEquals(key, entry.filled, draw.second)
                assertEquals(key, entry.evenOdd, draw.first.fillType == PathFillType.EvenOdd)
            }
        }
        assertTrue(iconPaths("absent-from-catalog").isEmpty())
    }
}
