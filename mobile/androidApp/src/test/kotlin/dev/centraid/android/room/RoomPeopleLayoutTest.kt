package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import androidx.compose.ui.text.TextLayoutResult
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomProse
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import dev.centraid.android.kit.KitGeometry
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
class RoomPeopleLayoutTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun letter(name: String, vararg rows: RoomRow) = RoomBlock(
        section = RoomSection(
            selector_id = "section/letter/$name",
            heading = name,
            rail = true,
            blocks = rows.map { RoomBlock(row = it) },
        ),
    )

    private fun show() {
        val room = Room(
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            key = "people",
            hue_key = "people",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(row = RoomRow(selector_id = "row/me", title = "Sara Reid", meta = "My card", box_hue = "neutral")),
                    letter("A", RoomRow(selector_id = "row/ada", title = "Ada Lindell", meta = "Friend · London · yesterday")),
                    letter("B", RoomRow(selector_id = "row/bea", title = "Bea Okafor", meta = "No touch logged yet")),
                ),
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = {}, onChange = {})
            }
        }
    }

    @Test
    fun myCardAndEveryLetterCardShareTheGutterEdges() {
        show()
        val page = rule.onRoot().getUnclippedBoundsInRoot()
        for (tag in listOf("row/me", "row/ada", "row/bea")) {
            val card = rule.onNodeWithTag(tag).getUnclippedBoundsInRoot()
            assertEquals(tag, KitGeometry.GUTTER.value, card.left.value, 0.6f)
            assertEquals(tag, (page.right - KitGeometry.GUTTER).value, card.right.value, 0.6f)
        }
    }

    @Test
    fun theIndexStripStandsInThePageMarginOutsideTheCards() {
        show()
        val strip = rule.onNodeWithTag("room-index-rail").getUnclippedBoundsInRoot()
        val card = rule.onNodeWithTag("row/ada").getUnclippedBoundsInRoot()
        assertEquals(KitGeometry.GUTTER.value, strip.width.value, 0.6f)
        assertEquals(card.right.value, strip.left.value, 0.6f)
        assertEquals(rule.onRoot().getUnclippedBoundsInRoot().right.value, strip.right.value, 0.6f)
    }

    @Test
    fun aGroupedSectionsWordsStartWhereAFactAndARowDo() {
        val room = Room(
            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
            key = "person/example",
            hue_key = "people",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(facts = RoomFacts(facts = listOf(RoomFact(label = "home", value_ = "12 Crescent Rd")))),
                    RoomBlock(
                        section = RoomSection(
                            selector_id = "with/notes",
                            heading = "Notes",
                            grouped = true,
                            blocks = listOf(
                                RoomBlock(prose = RoomProse(text = "Met at the summit.")),
                                RoomBlock(row = RoomRow(selector_id = "with/notes/n1", title = "Packing list")),
                            ),
                        ),
                    ),
                ),
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room = room, onTap = {}, onChange = {})
            }
        }
        val lefts = listOf("12 Crescent Rd", "Met at the summit.", "Packing list").map {
            rule.onNodeWithText(it, useUnmergedTree = true).getUnclippedBoundsInRoot().left.value
        }
        val expected = (KitGeometry.GUTTER * 2).value
        lefts.forEach { assertEquals(expected, it, 0.6f) }
    }

    @Test
    fun detailPartsThatFitStandOnOneLine() {
        show()
        val layouts = mutableListOf<TextLayoutResult>()
        rule.onNodeWithText("Friend · London · yesterday", useUnmergedTree = true)
            .fetchSemanticsNode()
            .config[SemanticsActions.GetTextLayoutResult]
            .action!!(layouts)
        assertEquals(1, layouts.single().lineCount)
    }
}
