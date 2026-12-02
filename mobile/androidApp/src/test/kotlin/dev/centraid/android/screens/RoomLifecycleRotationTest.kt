package dev.centraid.android.screens

import androidx.activity.ComponentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import android.os.Bundle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RoomLifecycleRotationTest {
    @Test
    fun configurationRecreationDoesNotSendBackground() {
        val controller = Robolectric.buildActivity(LifecycleProbeActivity::class.java).setup()
        val oldActivity = controller.get()

        controller.recreate()

        assertTrue(oldActivity.stoppedForConfigurationChange)
        assertEquals(0, oldActivity.backgroundStops)
    }

    @Test
    fun aRealActivityStopStillSendsBackground() {
        val controller = Robolectric.buildActivity(LifecycleProbeActivity::class.java).setup()
        val activity = controller.get()

        controller.pause().stop()

        assertEquals(1, activity.backgroundStops)
    }
}

class LifecycleProbeActivity : ComponentActivity() {
    var stoppedForConfigurationChange = false
        private set
    var backgroundStops = 0
        private set

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        lifecycle.addObserver(LifecycleEventObserver { owner, event ->
            if (event == Lifecycle.Event.ON_STOP) {
                stoppedForConfigurationChange = (owner as? ComponentActivity)?.isChangingConfigurations == true
                if (shouldBackgroundOnStop(owner)) backgroundStops += 1
            }
        })
    }
}
