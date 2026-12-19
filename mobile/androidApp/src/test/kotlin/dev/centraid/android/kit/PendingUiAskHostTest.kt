package dev.centraid.android.kit

import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.core.app.ActivityOptionsCompat
import dev.centraid.android.session.PendingUiAsk
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PendingUiAskHostTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun restoredHostReceivesOnlyTheRetriedPermissionsResult() = runBlocking {
        val launches = mutableListOf<Int>()
        val owner = object : ActivityResultRegistryOwner {
            override val activityResultRegistry = object : ActivityResultRegistry() {
                override fun <I, O> onLaunch(
                    requestCode: Int,
                    contract: ActivityResultContract<I, O>,
                    input: I,
                    options: ActivityOptionsCompat?,
                ) {
                    launches.add(requestCode)
                }
            }
        }
        val ask = PendingUiAsk<String, Boolean>()
        val first = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("first") }
        val restoration = StateRestorationTester(rule)
        restoration.setContent {
            CompositionLocalProvider(LocalActivityResultRegistryOwner provides owner) {
                ask.Host(ActivityResultContracts.RequestPermission())
            }
        }
        val oldCode = rule.runOnIdle { launches.single() }
        first.cancelAndJoin()
        val retry = async(start = CoroutineStart.UNDISPATCHED) { ask.ask("retry") }
        val newCode = rule.runOnIdle { launches.last() }
        assertNotEquals(oldCode, newCode)

        restoration.emulateSavedInstanceStateRestore()
        rule.runOnIdle {
            assertEquals(2, launches.size)
            owner.activityResultRegistry.dispatchResult(oldCode, false)
        }
        yield()
        assertFalse(retry.isCompleted)
        rule.runOnIdle { owner.activityResultRegistry.dispatchResult(newCode, true) }
        yield()
        assertTrue(retry.isCompleted)
        assertTrue(retry.await())
    }
}
