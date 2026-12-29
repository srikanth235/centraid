package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.EmptyState
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomEmpty
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomOption
import org.centraid.android.kit.EmptyStateView
import org.centraid.android.kit.KitChoice
import org.centraid.android.kit.KitSegment
import org.centraid.android.kit.KitTile
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitBorderedCard
import org.centraid.android.kit.kitCard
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
class RoomPrimitivesTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun checkSurfaces(dark: Boolean) {
        lateinit var view: View
        var card = Color.Unspecified
        var onFill = Color.Unspecified
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = dark) {
                card = Surface.card
                onFill = appAccent().onFill
                Row(Modifier.background(Color.Green)) {
                    Box(Modifier.testTag("plain").size(56.dp).kitCard())
                    Box(Modifier.testTag("field").size(56.dp).kitBorderedCard(RoundedCornerShape(20.dp), Color.Red)) {
                        Box(Modifier.fillMaxSize().background(Color.Blue))
                    }
                    KitTile("Check", Modifier.testTag("tile"), size = 40.dp, fill = Color.Magenta, shape = roomMarkShape(40.dp))
                    RoomMarkView(RoomMark(glyph = RoomGlyph(icon = "NewChat")), onTap = {}, modifier = Modifier.testTag("ask"))
                }
            }
        }
        val image = rule.runOnIdle { view.drawToBitmap() }
        val ask = rule.onNodeWithTag("ask").fetchSemanticsNode().boundsInRoot
        assertTrue(
            "Search glyph uses the foreground paired with the accent fill",
            (ask.left.toInt() until ask.right.toInt()).any { x -> image.getPixel(x, ask.center.y.toInt()) == onFill.toArgb() },
        )
        for (id in listOf("plain", "field", "tile")) {
            val bounds = rule.onNodeWithTag(id).fetchSemanticsNode().boundsInRoot
            val x = bounds.left.toInt()
            val y = bounds.top.toInt()
            val mid = bounds.center.y.toInt()
            assertEquals("clipped $id", Color.Green.toArgb(), image.getPixel(x + 1, y + 1))
            val fill = when (id) {
                "plain" -> card
                "field" -> Color.Blue
                else -> Color.Magenta
            }
            assertEquals("fill $id", fill.toArgb(), image.getPixel(x + 6, mid))
            if (id == "field") assertEquals(Color.Red.toArgb(), image.getPixel(x, mid))
        }
    }

    @Test fun cardTileAndFieldClipInLight() = checkSurfaces(false)

    @Test fun cardTileAndFieldClipInDark() = checkSurfaces(true)

    @Test
    fun choiceMenusCarrySelectionAndKeepTheirOwnDismissalRules() {
        val picks = mutableListOf<String>()
        val options = listOf("Home", "Work", "Travel", "Other")
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    KitChoice(options.map { KitSegment(it, it, it == "Home") }) { picks.add(it) }
                    RoomChoiceBlock(
                        RoomChoice(
                            selector_id = "categories",
                            label = "Categories",
                            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
                            multiple = true,
                            options = options.map { RoomOption(id = it, label = it, selected = it == "Home") },
                        ),
                        onChange = { picks.add(requireNotNull(it.option)) },
                    )
                }
            }
        }
        rule.onNodeWithTag("kit-choice").performClick()
        rule.onNodeWithTag("kit-choice-Home").assertIsSelected()
        rule.onNodeWithTag("kit-choice-Work").assertIsNotSelected().performClick()
        rule.onNodeWithTag("kit-choice-Work").assertDoesNotExist()
        rule.onNodeWithText("Categories").performClick()
        rule.onNodeWithTag("categories-Home").assertIsSelected()
        rule.onNodeWithTag("categories-Travel").assertIsNotSelected().performClick()
        rule.onNodeWithTag("categories-Other").performClick()
        assertEquals(listOf("Work", "Travel", "Other"), picks)
    }

    @Test
    fun emptyCardKeepsThePhoneImportAndBothRoomActionsIndependent() {
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    EmptyStateView(EmptyState(headline = "Contacts", action_label = "Import"), onAction = { taps.add("phone") })
                    RoomEmptyBlock(
                        RoomEmpty(
                            title = "Transactions",
                            glyph = RoomGlyph(icon = "Bank"),
                            body = "Start with a statement",
                            action = RoomAction(selector_id = "statement", label = "Import statement", enabled = true),
                            also = RoomAction(selector_id = "new", label = "New transaction", enabled = true),
                        ),
                        onTap = { taps.add(it) },
                    )
                }
            }
        }
        for (tag in listOf("kit-empty-action", "statement", "new")) rule.onNodeWithTag(tag).performClick()
        assertEquals(listOf("phone", "statement", "new"), taps)
    }
}
