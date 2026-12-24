package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.unit.Density
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.view.drawToBitmap
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomReady
import org.centraid.android.kit.HeaderKey
import org.centraid.android.kit.LocalBandOpaqueFallback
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
class RoomHeaderTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val header = RoomHeader(
        title = "Earlier versions",
        subtitle = "One version for each time you edit",
        back = RoomBack(label = "Lisbon trip", selector_id = "back", shown = "Lisbon trip"),
    )

    @Test
    fun anAddKeyWithAMenuOpensItAndSendsTheChoice() {
        val sent = mutableListOf<String>()
        val file = RoomMenuItem(selector_id = "add/picture", label = "Choose a file", enabled = true)
        val key = RoomKey(
            selector_id = "header/add",
            role = RoomKeyRole.ROOM_KEY_ROLE_ADD,
            icon = "Plus",
            label = "Add a photo",
            enabled = true,
            menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(file)))),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomKeyButton(key) { sent += it } } }
        rule.onNodeWithTag("header/add").performClick()
        rule.onNodeWithText("Choose a file").performClick()
        assertEquals(listOf("add/picture"), sent)
    }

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
    fun aKeyBesideATitleThatNearlyFitsDoesNotMoveThePage() {
        val twin = RoomHeader(title = "Budgets and recurring", back = header.back)
        val key = RoomKey(selector_id = "add", role = RoomKeyRole.ROOM_KEY_ROLE_ADD, icon = "Plus", label = "New budget", enabled = true)
        val shown = mapOf(
            "plain" to twin,
            "keyed" to twin.copy(keys = listOf(key)),
            "longer" to twin.copy(title = "Budgets and recurring charges", keys = listOf(key)),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.width(393.dp)) {
                    shown.forEach { (tag, header) ->
                        RoomHeaderSlot(RoomKind.ROOM_KIND_PUSHED_PAGE, header, onTap = {}, modifier = Modifier.testTag(tag))
                    }
                }
            }
        }
        fun height(tag: String) = rule.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot().height
        assertEquals(height("plain"), height("keyed"))
        assertTrue("a title that does not nearly fit wraps", height("longer") > height("plain"))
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
    fun thePhotosTitleWrapsAtTheLargestText() {
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(
                    LocalDensity provides Density(LocalDensity.current.density, 2f),
                    LocalHeaderGround provides HeaderGround.Photos,
                ) {
                    RoomHeaderSlot(
                        kind = RoomKind.ROOM_KIND_APP_PLACE,
                        header = RoomHeader(title = "Select items from this album", keys = listOf(RoomKey(selector_id = "done", label = "Done", role = RoomKeyRole.ROOM_KEY_ROLE_WORD))),
                        onTap = {},
                    )
                }
            }
        }
        assertTrue(rule.onNodeWithText("Select items from this album").getUnclippedBoundsInRoot().height > 36.dp * 2)
    }

    @Test
    fun aKeyOverPhotographsIsSolid() {
        lateinit var drawn: View
        rule.setContent {
            drawn = LocalView.current
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalBandOpaqueFallback provides true) {
                    Box(Modifier.background(Color.Black)) { HeaderKey("SortFilter", "Filter", "key") {} }
                }
            }
        }
        val key = rule.onNodeWithTag("key").fetchSemanticsNode().boundsInRoot
        val image = rule.runOnIdle { drawn.drawToBitmap() }
        assertEquals(Color.White, Color(image.getPixel(key.center.x.toInt(), (key.top + key.height / 8).toInt())))
    }

    @Test
    fun theLastWordOfThePhotosHeaderReadsOnAWhitePhotograph() {
        lateinit var drawn: View
        rule.setContent {
            drawn = LocalView.current
            Box(Modifier.background(Color.White)) {
                Box(Modifier.testTag("shade").size(100.dp, 180.dp).photoHeaderShade { 1f })
            }
        }
        val shade = rule.onNodeWithTag("shade").fetchSemanticsNode().boundsInRoot
        val lastWord = shade.bottom - with(rule.density) { PHOTO_HEADER_FADE.toPx() } - 2f
        val image = rule.runOnIdle { drawn.drawToBitmap() }
        val behindTheLastWord = Color(image.getPixel(shade.center.x.toInt(), lastWord.toInt()))
        assertTrue(1.05f / (behindTheLastWord.luminance() + 0.05f) >= 4.5f)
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
