package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomField
import centraid.core.v1.RoomFieldGroup
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMoney
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRepeat
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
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
class RoomDrawingTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun page(vararg blocks: RoomBlock) =
        Room(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, key = "page", ready = RoomReady(blocks = blocks.toList()))

    private fun show(resolver: RoomPhotoContentResolver = RoomPhotoContentResolver("") { emptyMap() }, room: () -> Room) {
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    RoomView(room = room(), onTap = {}, onChange = {})
                }
            }
        }
    }

    @Test
    fun anEmptyAmountAtALinesEndHasRoomForItsCaret() {
        val category = RoomField(selector_id = "category", text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_LINE, value_ = "Food"))
        val amount = RoomField(selector_id = "amount", money = RoomMoney(currency = "INR", display = "₹"))
        val split = RoomFieldGroup(selector_id = "split", row = true, fields = listOf(category, amount))
        show { page(RoomBlock(form = RoomForm(repeats = listOf(RoomRepeat(rows = listOf(split)))))) }
        assertTrue(rule.onNodeWithTag("amount-keypad", useUnmergedTree = true).getUnclippedBoundsInRoot().width >= 2.dp)
    }

    @Test
    fun aKeyAtARowsEndEndsWhereTheFiguresDo() {
        show {
            page(
                RoomBlock(row = RoomRow(selector_id = "keyed", title = "Rent", trailing = "Choose category", trailing_selector_id = "choose")),
                RoomBlock(row = RoomRow(selector_id = "figure", title = "Food", trailing = "₹450")),
            )
        }
        val ends = listOf("Choose category", "₹450").map {
            rule.onNodeWithText(it, useUnmergedTree = true).getUnclippedBoundsInRoot().right.value
        }
        assertEquals(ends[1], ends[0], 0.6f)
    }
}
