package org.centraid.android.room

import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhotoViewerChromeTest {
    @After
    fun leave() {
        PhotoViewerChrome.hidden = false
    }

    @Test
    fun theBarsGoBlackOnlyWhileTheControlsAreHiddenAndNothingElseIsOpen() {
        assertTrue(PhotoViewerChrome.barsHidden(chromeHidden = true, detailsOpen = false, slideshow = false))
        assertFalse(PhotoViewerChrome.barsHidden(chromeHidden = false, detailsOpen = false, slideshow = false))
        assertFalse(PhotoViewerChrome.barsHidden(chromeHidden = true, detailsOpen = true, slideshow = false))
        assertFalse(PhotoViewerChrome.barsHidden(chromeHidden = true, detailsOpen = false, slideshow = true))
    }

    @Test
    fun theWindowGroundFollowsTheFlagUntilTheViewerLeaves() {
        PhotoViewerChrome.hidden = true
        assertTrue(PhotoViewerChrome.hidden)
        PhotoViewerChrome.hidden = false
        assertFalse(PhotoViewerChrome.hidden)
    }

    @Test
    fun theStripStandsUnderEveryKindWhileTheControlsShow() {
        assertTrue(PhotoViewerChrome.showsStrip(false, false, false, neighbours = 5))
        assertFalse(PhotoViewerChrome.showsStrip(false, false, false, neighbours = 1))
        assertFalse(PhotoViewerChrome.showsStrip(true, false, false, neighbours = 5))
        assertFalse(PhotoViewerChrome.showsStrip(false, true, false, neighbours = 5))
        assertFalse(PhotoViewerChrome.showsStrip(false, false, true, neighbours = 5))
    }
}
