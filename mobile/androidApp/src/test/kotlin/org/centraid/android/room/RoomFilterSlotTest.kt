package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomFilterMenu
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** THE FUNNEL (#1284): a short kit menu, and the filters in their own sheet. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomFilterSlotTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val sheet = RoomMenu(
        selector_id = "filter/sheet",
        title = "Filter",
        sheet = true,
        sections = listOf(
            RoomMenuSection(
                heading = "Show",
                items = listOf(RoomMenuItem(selector_id = "filter/starred", label = "Starred", enabled = true)),
            ),
        ),
    )

    private fun item(id: String, label: String, checked: Boolean = false, opens: Boolean = false) =
        RoomMenuItem(selector_id = id, label = label, enabled = true, checked = checked, opens_filters = opens)

    private fun selectionMenu(id: String) = RoomMenu(
        selector_id = id,
        sections = listOf(
            RoomMenuSection(items = listOf(item("filter/select", "Select"))),
            RoomMenuSection(items = listOf(item("filter/open", "Filter", opens = true))),
        ),
    )

    @Test
    fun theMenuRowsAreKitRowsAndFilterOpensTheSheet() {
        val tapped = mutableListOf<String>()
        val filter = RoomFilterMenu(
            accessibility_label = "Select, Filter, Sort",
            menu = RoomMenu(
                selector_id = "notes-filter-menu",
                sections = listOf(
                    RoomMenuSection(items = listOf(item("filter/select", "Select"))),
                    RoomMenuSection(items = listOf(item("filter/open", "Filter", opens = true))),
                    RoomMenuSection(heading = "Sort", items = listOf(item("sort/updated", "Recently updated", checked = true))),
                ),
            ),
            filters = sheet,
        )
        rule.setContent { CentraidTheme(dark = false) { RoomFilterSlot(filter, onTap = { tapped += it }) } }

        rule.onNodeWithTag("notes-filter-menu").assertContentDescriptionEquals("Select, Filter, Sort").performClick()
        rule.onNodeWithTag("filter/select").assertHeightIsAtLeast(48.dp)
        rule.onNodeWithTag("filter/open").performClick()
        rule.onNodeWithTag("filter/starred").assertExists().performClick()
        rule.runOnIdle { assertEquals(listOf("filter/starred"), tapped) }
    }

    @Test
    fun aFunnelWithOnlyFiltersOpensTheSheetItself() {
        val filter = RoomFilterMenu(menu = RoomMenu(selector_id = "filters-only"), filters = sheet, accessibility_label = "Filter")
        rule.setContent { CentraidTheme(dark = false) { RoomFilterSlot(filter, onTap = {}) } }

        rule.onNodeWithTag("filters-only").performClick()
        rule.onNodeWithTag("filter/starred").assertExists()
    }

    @Test
    fun aSelectionOnlyMenuAnnouncesJustItsAction() {
        val filter = RoomFilterMenu(
            accessibility_label = "Select",
            menu = RoomMenu(
                selector_id = "reminders-filter-menu",
                sections = listOf(RoomMenuSection(items = listOf(item("filter/select", "Select")))),
            ),
        )
        val tapped = mutableListOf<String>()
        rule.setContent { CentraidTheme(dark = false) { RoomFilterSlot(filter, onTap = tapped::add) } }
        rule.onNodeWithTag("reminders-filter-menu").assertContentDescriptionEquals("Select").performClick()
        rule.onNodeWithTag("filter/select").performClick()
        rule.runOnIdle { assertEquals(listOf("filter/select"), tapped) }
    }

    @Test
    fun photosOffersSelectionInTheFilterMenu() {
        val tapped = mutableListOf<String>()
        val filter = RoomFilterMenu(
            accessibility_label = "Select, Show",
            menu = RoomMenu(
                selector_id = "photos-filter-menu",
                sections = listOf(
                    RoomMenuSection(items = listOf(item("filter/select", "Select"))),
                    RoomMenuSection(
                        heading = "Show",
                        items = listOf(item("filter/all", "All photos", checked = true), item("filter/starred", "Starred")),
                    ),
                ),
            ),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomFilterSlot(filter, onTap = tapped::add) } }

        rule.onNodeWithTag("photos-filter-menu").assertContentDescriptionEquals("Select, Show").performClick()
        rule.onNodeWithTag("filter/all").assertExists()
        rule.onNodeWithTag("filter/starred").assertExists()
        rule.onNodeWithTag("filter/select").assertHeightIsAtLeast(48.dp).performClick()
        rule.runOnIdle { assertEquals(listOf("filter/select"), tapped) }
    }

    @Test
    fun moneyOffersSelectionAndTheFilterSheetStillClosesWithShow() {
        val tapped = mutableListOf<String>()
        val filter = RoomFilterMenu(
            accessibility_label = "Select, Filter",
            menu = selectionMenu("money/filter"),
            filters = sheet,
            show_label = "Show 12",
        )
        rule.setContent { CentraidTheme(dark = false) { RoomFilterSlot(filter, onTap = { tapped += it }) } }

        rule.onNodeWithTag("money/filter").performClick()
        rule.onNodeWithTag("filter/select").performClick()
        rule.runOnIdle { assertEquals(listOf("filter/select"), tapped) }
        rule.onNodeWithTag("money/filter").performClick()
        rule.onNodeWithTag("filter/open").performClick()
        rule.onNodeWithContentDescription("Show 12").assertExists()
        rule.onNodeWithTag("filter-show").performClick()
        rule.waitForIdle()
        rule.onNodeWithTag("filter/starred").assertDoesNotExist()
        rule.runOnIdle { assertEquals(listOf("filter/select"), tapped) }
    }
}
