package org.centraid.android.kit

import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import org.centraid.android.session.UiEffectAsks
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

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

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class ScanDocumentDialogTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun lastPageCanBeReviewedAdjustedOrRetakenBeforeSaving() {
        val asks = UiEffectAsks()
        val review = ScanReview(Bitmap.createBitmap(140, 210, Bitmap.Config.ARGB_8888), ScanFrame.full)
        var answer: ScanNextAction? = null
        rule.setContent {
            LaunchedEffect(Unit) { answer = asks.scanNextPage.ask(MAX_SCAN_PAGES, review) }
            CentraidTheme(dark = false) { asks.scanNextPage.Host() }
        }
        rule.onNodeWithTag("scan-add-page").assertDoesNotExist()
        rule.onNodeWithTag("scan-mode-original").performClick()
        rule.runOnIdle { assertEquals(false, review.clean) }
        rule.onNodeWithTag("scan-edges").performClick()
        rule.onNodeWithTag("scan-corners").assertIsDisplayed()
        rule.onNodeWithTag("scan-finish-pdf").assertDoesNotExist()
        rule.onNodeWithTag("scan-apply-edges").performClick()
        rule.runOnIdle { assertEquals(true, review.clean) }
        rule.onNodeWithTag("scan-retake").performClick()
        rule.runOnIdle { assertEquals(ScanNextAction.RETAKE, answer) }
    }

    @Test
    fun replacementHostCanAnswerThePendingPagePrompt() {
        val asks = UiEffectAsks()
        val attached = mutableStateOf(true)
        var answer: ScanNextAction? = null
        val review = ScanReview(Bitmap.createBitmap(80, 120, Bitmap.Config.ARGB_8888), ScanFrame.full)
        rule.setContent {
            LaunchedEffect(Unit) { answer = asks.scanNextPage.ask(1, review) }
            CentraidTheme(dark = false) {
                if (attached.value) asks.scanNextPage.Host()
            }
        }
        rule.onNodeWithTag("scan-next-page-dialog").assertIsDisplayed()
        rule.runOnIdle { attached.value = false }
        rule.onNodeWithTag("scan-next-page-dialog").assertDoesNotExist()
        rule.runOnIdle { attached.value = true }
        rule.onNodeWithTag("scan-add-page").performClick()
        rule.runOnIdle { assertEquals(ScanNextAction.ADD_PAGE, answer) }
    }
}
