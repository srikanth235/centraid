package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import centraid.core.v1.RoomThumb
import centraid.core.v1.RoomThumbPicture
import centraid.core.v1.RoomWidget
import centraid.core.v1.RoomWidgetMosaic
import centraid.core.v1.RoomWidgetState
import centraid.core.v1.RoomWidgets
import centraid.core.v1.RoomWidgetRow
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class MosaicRefreshTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var pictures by mutableStateOf(listOf(RoomThumbPicture.ROOM_THUMB_PICTURE_ABSENT))

    private fun draw(asked: MutableList<List<String>>) {
        rule.setContent {
            val widget = RoomWidget(
                widget_key = "photos",
                name = "Photos",
                state = RoomWidgetState.ROOM_WIDGET_STATE_CONTENT,
                mosaic = RoomWidgetMosaic(thumbs = listOf(RoomThumb(ref = "photo-1")), pictures = pictures),
            )
            CentraidTheme(dark = false) {
                CompositionLocalProvider(
                    LocalRoomPhotoContentResolver provides RoomPhotoContentResolver("scope") { refs -> asked += refs; emptyMap() },
                ) {
                    RoomWidgetsBlock(
                        RoomWidgets(widgets = listOf(widget), rows = listOf(RoomWidgetRow(widget_keys = listOf("photos")))),
                        onTap = {},
                    )
                }
            }
        }
        rule.waitForIdle()
    }

    @Test
    fun aMosaicAsksAgainWhenAPreviewAndThenTheOriginalArrive() {
        val asked = mutableListOf<List<String>>()
        draw(asked)
        assertEquals(1, asked.size)
        pictures = listOf(RoomThumbPicture.ROOM_THUMB_PICTURE_STAND_IN)
        rule.waitForIdle()
        assertEquals(2, asked.size)
        pictures = listOf(RoomThumbPicture.ROOM_THUMB_PICTURE_WHOLE)
        rule.waitForIdle()
        assertEquals(3, asked.size)
    }
}
