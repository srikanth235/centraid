package dev.centraid.android.kit

import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.core.view.WindowCompat
import centraid.core.v1.Room
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import dev.centraid.android.room.RoomSheetModal
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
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
class SheetBarIconsTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    @Config(qualifiers = "night")
    fun aPageInASheetKeepsTheStatusBarReadableInDark() = assertDarkIcons(false, dark = true) { page() }

    @Test
    @Config(qualifiers = "notnight")
    fun aPageInASheetKeepsTheStatusBarReadableInLight() = assertDarkIcons(true, dark = false) { page() }

    @Test
    @Config(qualifiers = "night")
    fun aRoomInASheetKeepsTheStatusBarReadableInDark() = assertDarkIcons(false, dark = true) { room() }

    @Composable
    private fun page() = SheetRoom(title = "", onDismiss = {}, expanded = true) {}

    @Composable
    private fun room() = RoomSheetModal(
        room = Room(kind = RoomKind.ROOM_KIND_SHEET, ready = RoomReady()),
        onTap = {},
        onChange = {},
        onCanvas = {},
        modifier = Modifier,
    )

    private fun assertDarkIcons(expected: Boolean, dark: Boolean, sheet: @Composable () -> Unit) {
        rule.setContent { CentraidTheme(dark = dark) { sheet() } }
        rule.waitForIdle()
        val window = requireNotNull(ShadowDialog.getLatestDialog().window)
        assertEquals(expected, WindowCompat.getInsetsController(window, window.decorView).isAppearanceLightStatusBars)
    }
}
