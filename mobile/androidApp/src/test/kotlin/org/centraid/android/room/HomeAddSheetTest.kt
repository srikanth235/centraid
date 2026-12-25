package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCategoryGrid
import centraid.core.v1.RoomCategoryTile
import centraid.core.v1.RoomGlyph
import org.centraid.android.theme.CentraidTheme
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
class HomeAddSheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val names = listOf("Reminder", "Event", "Transaction", "Person", "Photo", "Document", "Health entry", "Locker item")

    private fun show(onTap: (String) -> Unit = {}) = rule.setContent {
        CentraidTheme(dark = false) {
            RoomBlockView(
                RoomBlock(
                    category_grid = RoomCategoryGrid(
                        choices = true,
                        tiles = names.map { RoomCategoryTile(selector_id = "add/$it", label = it, glyph = RoomGlyph(icon = "Check", hue_key = "app.reminders")) },
                    ),
                ),
                onTap = onTap,
                onChange = {},
            )
        }
    }

    private fun bounds(name: String) = rule.onNodeWithTag("add/$name", useUnmergedTree = true).getUnclippedBoundsInRoot()

    @Test
    fun theEightChoicesStandInTwoRowsOfFour() {
        val taps = mutableListOf<String>()
        show { taps += it }
        assertEquals(listOf(4, 4), names.groupingBy { bounds(it).top }.eachCount().values.toList())
        assertTrue(names.all { bounds(it).bottom - bounds(it).top >= 72.dp })
        rule.onNodeWithTag("add/Health entry", useUnmergedTree = true).performClick()
        assertEquals(listOf("add/Health entry"), taps)
    }

    @Test
    @Config(fontScale = 2f)
    fun atTheLargestTextTheyAreOneList() {
        show()
        assertEquals(8, names.map { bounds(it).top }.toSet().size)
        assertEquals(1, names.map { bounds(it).left }.toSet().size)
    }
}
