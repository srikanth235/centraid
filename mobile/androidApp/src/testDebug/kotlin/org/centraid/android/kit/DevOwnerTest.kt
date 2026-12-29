package org.centraid.android.kit

import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import centraid.core.v1.OwnerCheck
import centraid.core.v1.OwnerChecked
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DevOwnerTest {
    private val asked = Intent().putExtra("org.centraid.DEV_OWNER", "1")

    @After
    fun off() = DevOwner.read(null, null)

    @Test
    fun onlyALaunchOnTheDemoVaultThatAsksForItIsTheOwner() {
        for ((intent, seed, present) in listOf(
            Triple(asked, "00", true),
            Triple(asked, null, false),
            Triple(Intent(), "00", false),
            Triple(null, "00", false),
            Triple(Intent().putExtra("org.centraid.DEV_OWNER", "0"), "00", false),
        )) {
            DevOwner.read(intent, seed)
            assertEquals(present, DevOwner.present)
        }
    }

    @Test
    fun aLaunchesSeedStaysForWhoeverOpensTheVaultFirst() {
        assertEquals("ab", DevOwner.readSeed(Intent().putExtra("org.centraid.DEV_SEED", " AB ")))
        assertEquals(null, DevOwner.readSeed(Intent()))
        assertEquals("ab", DevOwner.seed)
    }

    @Test
    fun theOwnerCheckPassesOnlyWhileTheSwitchIsOn() = runTest {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        suspend fun outcome() = OwnerPrompt.check(context, OwnerCheck(ask = true)).owner_checked?.outcome
        assertNotEquals(OwnerChecked.Outcome.OUTCOME_SUCCEEDED, outcome())
        DevOwner.read(asked, "00")
        assertEquals(OwnerChecked.Outcome.OUTCOME_SUCCEEDED, outcome())
    }
}
