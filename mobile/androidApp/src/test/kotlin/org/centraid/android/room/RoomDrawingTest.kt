package org.centraid.android.room

import android.graphics.Bitmap
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.drawToBitmap
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomField
import centraid.core.v1.RoomFieldGroup
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomHero
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomMoney
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomPhotoColours
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoTileKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRepeat
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import centraid.core.v1.RoomThumb
import centraid.core.v1.RoomWall
import org.centraid.android.kit.Surface
import org.centraid.android.theme.CentraidTheme
import java.io.File
import kotlinx.coroutines.awaitCancellation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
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

    private lateinit var view: View
    private var ground = Color.Unspecified
    private var quiet = Color.Unspecified

    private fun page(vararg blocks: RoomBlock) =
        Room(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, key = "page", ready = RoomReady(blocks = blocks.toList()))

    private fun show(resolver: RoomPhotoContentResolver = RoomPhotoContentResolver("") { emptyMap() }, room: () -> Room) {
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                ground = Surface.page
                quiet = Surface.meta
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    RoomView(room = room(), onTap = {}, onChange = {})
                }
            }
        }
    }

    private fun pixels(at: Rect): List<Color> {
        val drawn = rule.runOnIdle { view.drawToBitmap() }
        return buildList {
            for (y in at.top.toInt() until at.bottom.toInt()) {
                for (x in at.left.toInt() until at.right.toInt()) add(Color(drawn.getPixel(x, y)))
            }
        }
    }

    private fun lineUp(words: String): TextAlign {
        val layouts = mutableListOf<TextLayoutResult>()
        rule.onNodeWithText(words, useUnmergedTree = true)
            .fetchSemanticsNode()
            .config[SemanticsActions.GetTextLayoutResult]
            .action!!(layouts)
        assertTrue("the words wrap", layouts.single().lineCount > 1)
        return layouts.single().layoutInput.style.textAlign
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

    @Test
    fun aDocumentsPageIsWholeInItsTileAndAPictureFillsIt() {
        val picture = File(rule.activity.cacheDir, "doc-preview-page.png")
        val tall = Bitmap.createBitmap(100, 300, Bitmap.Config.ARGB_8888)
        tall.eraseColor(Color.Red.toArgb())
        for (y in 0 until 30) for (x in 0 until 100) tall.setPixel(x, y, Color.Blue.toArgb())
        picture.outputStream().use { tall.compress(Bitmap.CompressFormat.PNG, 100, it) }
        fun card(id: String, type: String) =
            RoomDocCard(selector_id = id, title = id, thumb = RoomThumb(content_hash = "page", media_type = type))
        val cards = RoomDocCards(cards = listOf(card("page", "application/pdf"), card("picture", "image/png")))
        show(RoomPhotoContentResolver("docs", documentFile = { picture.path }) { emptyMap() }) { page(RoomBlock(doc_cards = cards)) }
        fun drawn(id: String): Set<Color> {
            val tile = rule.onNodeWithTag(id).fetchSemanticsNode().boundsInRoot
            return pixels(tile).toSet()
        }
        rule.waitUntil(10_000) { Color.Red in drawn("page") && Color.Red in drawn("picture") }
        assertTrue("the page's first lines are there", Color.Blue in drawn("page"))
        assertTrue("a picture is cropped to fill", Color.Blue !in drawn("picture"))
    }

    @Test
    fun aFilterShowsThePhotoWhileTheBigOneIsStillAskedFor() {
        val picture = File(rule.activity.cacheDir, "look.png")
        val red = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.Red.toArgb()) }
        picture.outputStream().use { red.compress(Bitmap.CompressFormat.PNG, 100, it) }
        val filters = RoomChoice(
            selector_id = "filters", label = "Filters", style = RoomChoiceStyle.ROOM_CHOICE_STYLE_LOOKS, mark = RoomMark(thumb = RoomThumb(ref = "photo", hue_key = "photos")),
            options = listOf(RoomOption(id = "none", label = "Original", selected = true, colours = RoomPhotoColours(unchanged = true))),
        )
        val photos = RoomPhotoContentResolver("photos", coversResolver = { refs -> refs.associateWith { picture.path } }) { awaitCancellation() }
        show(photos) { page(RoomBlock(choice = filters)) }
        rule.waitUntil(10_000) { Color.Red in pixels(rule.onNodeWithTag("filters-none").fetchSemanticsNode().boundsInRoot) }
    }

    @Test
    fun aVideosLengthIsQuietInkUntilItsPictureComes() {
        val video = RoomPhotoTile(
            selector_id = "video",
            kind = RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO,
            duration_label = "0:03",
            thumb = RoomThumb(ref = "coming"),
        )
        show { page(RoomBlock(photo_grid = RoomPhotoGrid(sections = listOf(RoomPhotoSection(tiles = listOf(video)))))) }
        val layouts = mutableListOf<TextLayoutResult>()
        rule.onNodeWithText("0:03", useUnmergedTree = true)
            .fetchSemanticsNode()
            .config[SemanticsActions.GetTextLayoutResult]
            .action!!(layouts)
        assertEquals(quiet, layouts.single().layoutInput.style.color)
        assertEquals(null, layouts.single().layoutInput.style.shadow)
    }

    @Test
    fun anOpenedLockerStartsAtItsTop() {
        val rows = (0 until 40).map { RoomBlock(row = RoomRow(selector_id = "row/$it", title = "Row $it")) }
        var locked by mutableStateOf(true)
        show { if (locked) page(RoomBlock(wall = RoomWall(title = "Locker is locked")), *rows.toTypedArray()) else page(*rows.toTypedArray()) }
        rule.onNodeWithTag("room-scroll-content").performScrollToIndex(20)
        rule.runOnIdle { locked = false }
        rule.onNodeWithText("Row 0").assertIsDisplayed()
    }

    @Test
    fun nothingShowsBelowARuledFoot() {
        val foot = RoomSection(
            selector_id = "section/version-foot",
            pinned = true,
            ruled = true,
            blocks = listOf(RoomBlock(actions = RoomActions(actions = listOf(RoomAction(selector_id = "restore", label = "Restore", enabled = true))))),
        )
        val rows = (0 until 40).map { RoomBlock(row = RoomRow(selector_id = "row/$it", title = "Row $it")) }
        show { page(*rows.toTypedArray(), RoomBlock(section = foot)) }
        val bar = 48
        rule.runOnUiThread {
            val insets = WindowInsetsCompat.Builder()
                .setInsets(WindowInsetsCompat.Type.navigationBars(), Insets.of(0, 0, 0, bar))
                .build()
            ViewCompat.dispatchApplyWindowInsets(view, insets)
        }
        val screen = rule.onRoot().fetchSemanticsNode().boundsInRoot
        val key = rule.onNodeWithTag("restore").fetchSemanticsNode().boundsInRoot
        assertTrue("the key stands above the system's bar", key.bottom <= screen.bottom - bar)
        assertNotEquals(Color.Unspecified, ground)
        assertEquals(setOf(ground), pixels(Rect(0f, screen.bottom - bar, screen.right, screen.bottom)).toSet())
    }

    @Test
    fun wordsThatWrapKeepTheSideTheyStandOn() {
        val done = "No new rows. Everything in statement-december.csv is already in the savings account."
        val days = "Every week on Monday, Tuesday, Wednesday, Thursday and Friday"
        show {
            page(
                RoomBlock(hero = RoomHero(title = done)),
                RoomBlock(facts = RoomFacts(inline_ = true, facts = listOf(RoomFact(label = "Repeat", value_ = days)))),
            )
        }
        assertEquals(TextAlign.Center, lineUp(done))
        assertEquals(TextAlign.End, lineUp(days))
    }
}
