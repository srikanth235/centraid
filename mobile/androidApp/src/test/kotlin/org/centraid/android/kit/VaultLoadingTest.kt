package org.centraid.android.kit

import org.centraid.design.KitWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VaultLoadingTest {
    @Test
    fun aQuickOpenNeverShowsAMessage() {
        assertEquals(VaultLoading.Stage.Mark, VaultLoading.stage(0))
        assertEquals(VaultLoading.Stage.Mark, VaultLoading.stage(999))
    }

    @Test
    fun theLoaderComesAfterOneSecondAndTheExtraLineAfterTen() {
        assertEquals(VaultLoading.Stage.Loader, VaultLoading.stage(1000))
        assertEquals(VaultLoading.Stage.Loader, VaultLoading.stage(9999))
        assertEquals(VaultLoading.Stage.Still, VaultLoading.stage(10_000))
    }

    @Test
    fun onlyADrawnScreenOrAProblemEndsTheWait() {
        assertFalse(VaultLoading.ended(drawn = false, problem = false))
        assertTrue(VaultLoading.ended(drawn = true, problem = false))
        assertTrue(VaultLoading.ended(drawn = false, problem = true))
    }

    @Test
    fun theTitleSaysWhetherThereWasAVault() {
        assertEquals(KitWords.VAULT_SETTING_UP_TITLE, VaultLoading.title(hadVault = false))
        assertEquals(KitWords.VAULT_OPENING_TITLE, VaultLoading.title(hadVault = true))
    }
}
