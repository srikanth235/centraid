package org.centraid.android.kit

import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import centraid.core.v1.OwnerCheck
import centraid.core.v1.OwnerChecked
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ReleaseOwnerTest {
    private val asked = Intent().putExtra("org.centraid.DEV_OWNER", "1")

    @Test
    fun evenADemoLaunchCannotSetTheOwner() {
        for (seed in listOf("00", null)) {
            DevOwner.read(asked, seed)
            assertFalse(DevOwner.present)
        }
    }

    @Test
    fun aReleaseBuildNeverTakesTheDemoSeed() {
        assertNull(DevOwner.readSeed(Intent().putExtra("org.centraid.DEV_SEED", "ab")))
        assertNull(DevOwner.seed)
    }

    @Test
    fun demoFlagsNeverSatisfyAReleaseOwnerCheck() = runTest {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        DevOwner.read(asked, "00")
        val answer = OwnerPrompt.check(context, OwnerCheck(ask = true))
        assertNotEquals(OwnerChecked.Outcome.OUTCOME_SUCCEEDED, answer.owner_checked?.outcome)
    }
}
