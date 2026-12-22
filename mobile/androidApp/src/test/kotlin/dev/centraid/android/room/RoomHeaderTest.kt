package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.unit.Density
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import dev.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomHeaderTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val header = RoomHeader(
        title = "Earlier versions",
        subtitle = "One version for each time you edit",
        back = RoomBack(label = "Lisbon trip", selector_id = "back", shown = "Lisbon trip"),
    )

    @Test
    fun aPushedPagesBackKeyIsA48dpTargetOnTheTitlesRow() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomHeaderSlot(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, header = header, onTap = {})
            }
        }
        val back = rule.onNodeWithTag("back").getUnclippedBoundsInRoot()
        val title = rule.onNodeWithText("Earlier versions").getUnclippedBoundsInRoot()
        assertEquals(48.dp, back.width)
        assertEquals(48.dp, back.height)
        assertTrue(title.left >= back.right)
        assertTrue(title.top < back.bottom)
        assertTrue(rule.onNodeWithTag("room-header").getUnclippedBoundsInRoot().height >= 72.dp)
    }

    @Test
    fun aLongTitleWrapsAtTheLargestTextAndIsNeverCut() {
        val long = header.copy(title = "Earlier versions of the Lisbon trip packing list and flights")
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, 2f)) {
                    RoomHeaderSlot(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, header = long, onTap = {})
                }
            }
        }
        rule.onNodeWithText(long.title).assertIsDisplayed()
        val title = rule.onNodeWithText(long.title).getUnclippedBoundsInRoot()
        val row = rule.onNodeWithTag("room-header").getUnclippedBoundsInRoot()
        assertTrue(title.height > 36.dp * 2)
        assertTrue(row.height >= title.height)
    }

    @Test
    fun theBackKeyStaysLevelWithTheTitlesFirstLineWhenTheTitleWraps() {
        val long = header.copy(title = "Earlier versions of the Lisbon trip packing list and flights")
        var line = 0.dp
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, 2f)) {
                    line = with(LocalDensity.current) { 36.sp.toDp() }
                    RoomHeaderSlot(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, header = long, onTap = {})
                }
            }
        }
        val back = rule.onNodeWithTag("back").getUnclippedBoundsInRoot()
        val title = rule.onNodeWithText(long.title).getUnclippedBoundsInRoot()
        val firstLineMiddle = title.top + line / 2
        assertTrue(back.top + 24.dp in firstLineMiddle - 1.dp..firstLineMiddle + 1.dp)
    }

    @Test
    fun aVeryLongTitleStopsAtThreeLinesAtNormalSizes() {
        val long = header.copy(title = List(40) { "word" }.joinToString(" "))
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomHeaderSlot(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, header = long, onTap = {})
            }
        }
        val title = rule.onNodeWithText(long.title).getUnclippedBoundsInRoot()
        assertTrue(title.height <= 36.dp * 3 + 1.dp)
    }

    @Test
    fun theYearViewKeepsThePagesHeader() {
        val room = Room(
            key = "calendar",
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            header_ = RoomHeader(title = "Calendar", subtitle = "2026"),
            ready = RoomReady(
                blocks = listOf(RoomBlock(calendar_grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR))),
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) }
        }
        rule.onNodeWithTag("room-header").assertIsDisplayed()
        rule.onNodeWithText("Calendar").assertIsDisplayed()
    }
}
