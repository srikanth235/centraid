package dev.centraid.android.kit

import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.Modifier
import centraid.core.v1.CourtyardMark
import dev.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class CourtyardComposeTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun everyMarkDraws(scale: Float) {
        Settings.Global.putFloat(rule.activity.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, scale)
        rule.setContent {
            CentraidTheme(dark = false) {
                CourtyardMarkView(CourtyardMark(lit = CourtyardRooms.A, coming = CourtyardRooms.B), Modifier.testTag("mark"), fillIn = true, description = "One of four rooms ready")
                CourtyardMarkView(CourtyardMark(bar = true, lit = CourtyardRooms.D), Modifier.testTag("bar"))
                CourtyardLoader(Modifier.testTag("loader"), description = "Loading")
                ThinkingMark(thinking = true, modifier = Modifier.testTag("thinking"))
                DoorsOpenMark(opens = 0, modifier = Modifier.testTag("doors"))
            }
        }
        for (tag in listOf("mark", "bar", "loader", "thinking", "doors")) rule.onNodeWithTag(tag).assertIsDisplayed()
    }

    @Test
    fun everyMarkDrawsWithAnimationsOn() = everyMarkDraws(1f)

    @Test
    fun everyMarkDrawsWithAnimationsOff() = everyMarkDraws(0f)
}
