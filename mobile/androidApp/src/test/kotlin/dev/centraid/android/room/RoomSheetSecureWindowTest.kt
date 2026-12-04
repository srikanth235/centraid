package dev.centraid.android.room

import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import centraid.core.v1.Room
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class RoomSheetSecureWindowTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun aSheetProtectsItsOwnWindowWhenItsRoomBecomesSecure() {
        val secure = mutableStateOf(false)
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomSheetModal(
                    room = Room(kind = RoomKind.ROOM_KIND_SHEET, ready = RoomReady(), secure = secure.value),
                    onTap = {},
                    onChange = {},
                    onCanvas = {},
                    modifier = Modifier,
                )
            }
        }
        rule.waitForIdle()
        val dialog = requireNotNull(ShadowDialog.getLatestDialog())
        val window = requireNotNull(dialog.window)
        assertFalse(window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)

        rule.runOnIdle { secure.value = true }
        rule.waitForIdle()
        assertSame(dialog, ShadowDialog.getLatestDialog())
        assertTrue(window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
        assertFalse(rule.activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
    }

    @Test
    fun anOrdinarySheetInheritsProtectionFromItsParentWindow() {
        rule.activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomSheetModal(
                    room = Room(kind = RoomKind.ROOM_KIND_SHEET, ready = RoomReady()),
                    onTap = {},
                    onChange = {},
                    onCanvas = {},
                    modifier = Modifier,
                )
            }
        }
        rule.waitForIdle()
        val window = requireNotNull(ShadowDialog.getLatestDialog().window)
        assertTrue(window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
    }

}
