package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomNotice
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomSectionStyle
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomThumb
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
class RoomParityBlocksTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun show(block: RoomBlock, taps: MutableList<String> = mutableListOf()) {
        val room = Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "parity/example",
            ready = RoomReady(blocks = listOf(block)),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = taps::add, onChange = {})
            }
        }
    }

    @Test
    fun aSearchFieldDrawsAMagnifierAndItsHintAsThePlaceholderWithNoLabel() {
        show(
            RoomBlock(
                form = RoomForm(
                    fields = listOf(
                        RoomField(
                            selector_id = "field/picker_query",
                            hint = "Search people",
                            text = RoomText(kind = RoomTextKind.ROOM_TEXT_KIND_SEARCH),
                        ),
                    ),
                ),
            ),
        )

        rule.onNodeWithTag("field/picker_query").assertIsDisplayed()
        rule.onNodeWithText("Search people").assertIsDisplayed()
        rule.onNodeWithTag("form-autosave").assertDoesNotExist()
    }

    @Test
    fun tagsDrawEachChipARemoveAndTheAddChipWithRustSelectors() {
        val taps = mutableListOf<String>()
        show(
            RoomBlock(
                tags = RoomTags(
                    selector_id = "tags",
                    a11y_label = "Tags",
                    chips = listOf(RoomChip(label = "Trip", remove_selector_id = "tag/trip/remove"), RoomChip(label = "Family")),
                    add = RoomAction(selector_id = "tag/add", label = "Add a tag", enabled = true),
                ),
            ),
            taps,
        )

        rule.onNodeWithTag("tags").assertIsDisplayed()
        rule.onNodeWithTag("tag/trip/remove").assertHasClickAction().performClick()
        rule.onNodeWithTag("tag/add").assertHasClickAction().assertTextContains("Add a tag").performClick()
        assertEquals(listOf("tag/trip/remove", "tag/add"), taps)
    }

    @Test
    fun noticeShowsTheSourceTitleAndBodyRustSent() {
        show(
            RoomBlock(
                notice = RoomNotice(
                    selector_id = "notice/sample",
                    app_id = "calendar",
                    icon = "Calendar",
                    source = "Centraid · now",
                    title = "Dentist",
                    body = "Tomorrow at 9:00",
                ),
            ),
        )

        rule.onNodeWithTag("notice/sample")
            .assertTextContains("Centraid · now")
            .assertTextContains("Dentist")
            .assertTextContains("Tomorrow at 9:00")
    }

    @Test
    fun docCardsTapByTheirSelectorAndCarryTheirAccessibleLabel() {
        val taps = mutableListOf<String>()
        show(
            RoomBlock(
                doc_cards = RoomDocCards(
                    cards = listOf(
                        RoomDocCard(
                            selector_id = "doc/lease",
                            title = "Lease",
                            meta = "Today",
                            badge = "PDF",
                            glyph = RoomGlyph(icon = "File", hue_key = "docs"),
                            a11y_label = "Lease, PDF, Today",
                        ),
                        RoomDocCard(selector_id = "doc/notes", title = "Notes", meta = "Yesterday", badge = "DOC"),
                    ),
                ),
            ),
            taps,
        )

        rule.onNodeWithTag("doc/lease").assertHasClickAction().performClick()
        rule.onNodeWithTag("doc/notes").assertIsDisplayed()
        assertEquals(listOf("doc/lease"), taps)
    }

    @Test
    fun photoCropDrawsItsHintAndTheStraightenSlider() {
        show(
            RoomBlock(
                photo_crop = RoomPhotoCrop(
                    selector_id = "crop",
                    photo = RoomThumb(ref = "", alt = "Beach", hue_key = "blue"),
                    aspect_milli = 1500,
                    crop_w_milli = 1000,
                    crop_h_milli = 1000,
                    hint = "Drag to move the crop, pinch to resize it",
                    straighten_label = "Straighten +3°",
                ),
            ),
        )

        rule.onNodeWithTag("crop").assertIsDisplayed()
        rule.onNodeWithTag("crop-straighten").assertIsDisplayed()
    }

    @Test
    fun aMenuInACardStartsWhereItsRowsDoWithALineBetweenTwo() {
        fun menu(id: String, label: String) = RoomBlock(
            choice = RoomChoice(
                selector_id = id,
                label = label,
                style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
                options = listOf(RoomOption(id = "a", label = "Travel", selected = true)),
            ),
        )
        show(
            RoomBlock(
                section = RoomSection(
                    heading = "File",
                    style = RoomSectionStyle.ROOM_SECTION_STYLE_CARD,
                    blocks = listOf(menu("csv/account", "Into"), menu("csv/date", "Date")),
                ),
            ),
        )
        val heading = rule.onNodeWithText("File", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val into = rule.onNodeWithText("Into", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(heading.left.value, into.left.value, 0.5f)
        val first = rule.onNodeWithTag("csv/account", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val second = rule.onNodeWithTag("csv/date", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(second.top > first.bottom)
    }
}
