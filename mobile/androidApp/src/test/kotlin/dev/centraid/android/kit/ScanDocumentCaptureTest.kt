package dev.centraid.android.kit

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ScanDocumentCaptureTest {
    @Test
    fun largeCapturesAreDecodedWithinTheBitmapBudget() {
        assertEquals(2, boundedDecodeSampleSize(4_000, 3_000))
        assertEquals(8, boundedDecodeSampleSize(12_000, 12_000))
        assertThrows(IllegalArgumentException::class.java) { boundedDecodeSampleSize(0, 100) }
    }

    @Test
    fun cameraExifRotationIsAppliedToThePdfPage() {
        assertEquals(90, rotationForExifOrientation(6))
        assertEquals(180, rotationForExifOrientation(3))
        assertEquals(270, rotationForExifOrientation(8))
        assertEquals(0, rotationForExifOrientation(1))
    }

    @Test
    fun mirroredExifOrientationsAreAppliedInsteadOfDropped() {
        val horizontal = floatArrayOf(1f, 0f)
        matrixForExifOrientation(2).mapPoints(horizontal)
        assertEquals(-1f, horizontal[0], 0f)
        assertEquals(0f, horizontal[1], 0f)

        val vertical = floatArrayOf(0f, 1f)
        matrixForExifOrientation(4).mapPoints(vertical)
        assertEquals(0f, vertical[0], 0f)
        assertEquals(-1f, vertical[1], 0f)

        val transpose = floatArrayOf(1f, 0f)
        matrixForExifOrientation(5).mapPoints(transpose)
        assertEquals(0f, transpose[0], 0f)
        assertEquals(1f, transpose[1], 0f)
    }
}
