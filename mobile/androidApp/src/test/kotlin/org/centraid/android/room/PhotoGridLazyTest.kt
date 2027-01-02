package org.centraid.android.room

import android.graphics.Bitmap
import androidx.compose.ui.graphics.asImageBitmap
import org.centraid.android.kit.LibraryThumbnails
import kotlinx.coroutines.runBlocking
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsActions
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomTab
import centraid.core.v1.RoomPhotoZoom
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoRunPicked
import centraid.core.v1.RoomPhotoScrubber
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoTileKind
import centraid.core.v1.RoomPhotoShelf
import centraid.core.v1.RoomPhotoShelves
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomPhotoVerb
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSearch
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomThumb
import centraid.core.v1.RoomTransition
import org.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.runner.RunWith
import org.junit.rules.TemporaryFolder
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class PhotoGridLazyTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    @get:Rule val media = TemporaryFolder()

    @Test
    fun libraryUsesTheMeasuredHeaderOnTheFirstFrameAndOnResize() {
        val seen = mutableListOf<androidx.compose.ui.unit.Dp>()
        var headerHeight by mutableStateOf(128.dp)
        rule.setContent {
            PhotoLibraryStage(
                content = {
                    val inset = LocalPhotoHeaderInset.current
                    androidx.compose.runtime.SideEffect { seen.add(inset) }
                    Column(Modifier.fillMaxSize()) {}
                },
                header = { Column(Modifier.photoHeaderShade { 1f }.height(headerHeight)) {} },
            )
        }
        rule.runOnIdle {
            assertEquals(128.dp, seen.first())
            seen.clear()
            headerHeight = 156.dp
        }
        rule.runOnIdle { assertEquals(156.dp, seen.first()) }
    }

    @Test
    fun videoEditIsDisabledAndStarStillResponds() {
        val tapped = mutableListOf<String>()
        val viewer = RoomPhotoViewer(
            toolbar = listOf(
                RoomPhotoVerb(action = RoomAction(selector_id = "edit", label = "Edit", icon = "Edit", enabled = false)),
                RoomPhotoVerb(action = RoomAction(selector_id = "star", label = "Star", icon = "Star", enabled = true)),
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(grid = RoomPhotoGrid(viewer = viewer), onTap = tapped::add, onChange = {}, onCanvas = {})
            }
        }
        rule.onNodeWithTag("edit").assertIsNotEnabled()
        rule.onNodeWithTag("star").assertIsEnabled().performClick()
        rule.runOnIdle { assertEquals(listOf("star"), tapped) }
    }

    @Test
    fun shelfHonoursDisabledActions() {
        val shelf = RoomPhotoShelf(
            selector_id = "shelf",
            title = "Places",
            action = RoomAction(selector_id = "name", label = "Name this place", enabled = false),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomPhotoShelvesBlock(RoomPhotoShelves(shelves = listOf(shelf)), onTap = {})
            }
        }
        rule.onNodeWithTag("name", useUnmergedTree = true).assertIsNotEnabled()
    }

    @Test
    fun searchResolvesTopAndGroupedPhotoRowsInOneBatch() {
        fun hit(ref: String, title: String) = RoomBlock(
            row = RoomRow(title = title, mark = RoomMark(thumb = RoomThumb(ref = ref, alt = title))),
        )
        val room = Room(
            key = "home/search",
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            search = RoomSearch(open_ = true, selector_id = "search", term = "lisbon"),
            ready = RoomReady(blocks = listOf(
                RoomBlock(section = RoomSection(selector_id = "top", blocks = listOf(hit("one", "Top photo")))),
                RoomBlock(section = RoomSection(selector_id = "photos", blocks = listOf(
                    hit("one", "First photo"), hit("two", "Second photo"), hit("/untrusted", "Missing photo"),
                ))),
            )),
        )
        val image = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888)
        image.eraseColor(android.graphics.Color.MAGENTA)
        val preview = media.newFile("preview.png")
        preview.outputStream().use { image.compress(Bitmap.CompressFormat.PNG, 100, it) }
        image.recycle()
        val requests = mutableListOf<List<String>>()
        val resolver = RoomPhotoContentResolver("room-scope") { refs ->
            requests.add(refs)
            refs.associateWith { preview.absolutePath }
        }
        rule.setContent {
            CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) }
            }
        }

        rule.onNodeWithContentDescription("Top photo").assertIsDisplayed()
        rule.onNodeWithContentDescription("Second photo").assertIsDisplayed()
        rule.runOnIdle { assertEquals(listOf(listOf("one", "two")), requests) }
    }

    @Test
    fun returningToPhotosShowsBothCachedTilesBeforeTheResolverAnswers() {
        val cache = LibraryThumbnails()
        val tiles = listOf("image", "video").map { kind ->
            val type = if (kind == "video") {
                RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO
            } else {
                RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_PHOTO
            }
            RoomPhotoTile(selector_id = "tile/$kind", thumb = RoomThumb(ref = kind), kind = type)
        }
        val bitmap = Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).asImageBitmap()
        runBlocking {
            tiles.forEach { tile ->
                val ref = requireNotNull(tile.thumb).ref
                cache.load(ref, "content://media/external/$ref/media/1", 288) { bitmap }
            }
        }
        val resolver = RoomPhotoContentResolver("photos", thumbnails = cache) { kotlinx.coroutines.awaitCancellation() }
        var open by mutableStateOf(true)
        rule.setContent {
            if (open) {
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    CentraidTheme(dark = false) {
                        PhotoGridCanvas(
                            grid = RoomPhotoGrid(library = true, sections = listOf(RoomPhotoSection(tiles = tiles))),
                            onTap = {}, onChange = {}, onCanvas = {},
                        )
                    }
                }
            }
        }
        repeat(2) {
            rule.onNodeWithTag("photo-image-thumbnail", useUnmergedTree = true).assertIsDisplayed()
            rule.onNodeWithTag("photo-video-thumbnail", useUnmergedTree = true).assertIsDisplayed()
            rule.runOnIdle { open = false }
            rule.waitForIdle()
            rule.runOnIdle { open = true }
        }
        cache.close()
    }

    @Test
    fun aNewThumbnailCacheKeepsTheTilesOnScreenAndAsksForEveryOneAgain() {
        val first = LibraryThumbnails()
        val bitmap = Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).asImageBitmap()
        val path = "content://media/external/images/media/1"
        runBlocking { first.load("one", path, 288) { bitmap } }
        val asked = mutableListOf<List<String>>()
        var answers = true
        var cache by mutableStateOf(first)
        var photos by mutableStateOf(1)
        rule.setContent {
            val resolver = RoomPhotoContentResolver(
                "photos",
                thumbnails = cache,
                tileResolver = { refs ->
                    asked.add(refs)
                    if (answers) refs.associateWith { path } else null
                },
            ) { emptyMap() }
            CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                CentraidTheme(dark = false) {
                    PhotoGridCanvas(
                        grid = RoomPhotoGrid(
                            library = true,
                            sections = listOf(RoomPhotoSection(tiles = List(photos - 1) {
                                RoomPhotoTile(selector_id = "tile/new$it", thumb = RoomThumb(ref = "new$it"))
                            } + RoomPhotoTile(selector_id = "tile/one", thumb = RoomThumb(ref = "one")))),
                        ),
                        onTap = {}, onChange = {}, onCanvas = {},
                    )
                }
            }
        }
        rule.onNodeWithTag("photo-image-thumbnail", useUnmergedTree = true).assertIsDisplayed()
        rule.runOnIdle {
            answers = false
            photos = 7
            cache = first.renewed()
        }
        rule.onNodeWithTag("photo-image-thumbnail", useUnmergedTree = true).assertIsDisplayed()
        rule.runOnIdle {
            assertEquals(2, asked.count { "one" in it })
            cache.close()
        }
    }

    @Test
    fun gridTilesAskForTheirThumbnailAndNeverThePreview() {
        val tiles = (0 until 6).map { RoomPhotoTile(selector_id = "photo/$it", thumb = RoomThumb(ref = "p$it")) }
        val tileRequests = mutableListOf<String>()
        val pictureRequests = mutableListOf<String>()
        val resolver = RoomPhotoContentResolver(
            "room-scope",
            tileResolver = { refs -> tileRequests.addAll(refs); emptyMap() },
        ) { refs -> pictureRequests.addAll(refs); emptyMap() }
        rule.setContent {
            CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                CentraidTheme(dark = false) {
                    PhotoGridCanvas(
                        grid = RoomPhotoGrid(sections = listOf(RoomPhotoSection(tiles = tiles))),
                        onTap = {},
                        onChange = {},
                        onCanvas = {},
                    )
                }
            }
        }

        rule.runOnIdle {
            assertEquals((0 until 6).map { "p$it" }, tileRequests)
            assertEquals(emptyList<String>(), pictureRequests)
        }
    }

    @Test
    fun sectionsSharingADateKeepTheirRowsUnique() {
        fun section(prefix: String) = RoomPhotoSection(
            date = "2026-03-02",
            heading = "2 March",
            tiles = (0 until 4).map { RoomPhotoTile(selector_id = "$prefix/$it") },
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(sections = listOf(section("a"), section("b"))),
                    onTap = {},
                    onChange = {},
                    onCanvas = {},
                )
            }
        }
        rule.onNodeWithTag("a/0").assertIsDisplayed()
        rule.onNodeWithTag("b/0").assertIsDisplayed()
    }

    @Test
    fun thumbnailsLookOnlyOneRowPastTheViewport() {
        assertEquals(IntRange.EMPTY, thumbnailRows(null, null, 10_000))
        assertEquals(0..5, thumbnailRows(0, 4, 10_000))
        assertEquals(499..505, thumbnailRows(500, 504, 10_000))
        assertEquals(996..999, thumbnailRows(997, 999, 1_000))
    }

    @Test
    fun showingZoomWhileScrollingDoesNotResizeTheLibraryFooter() {
        val grid = RoomPhotoGrid(
            library = true,
            zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL,
            sections = listOf(RoomPhotoSection(tiles = List(120) { RoomPhotoTile(selector_id = "photo/$it") })),
        )
        val room = Room(
            key = "photos",
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            band = RoomBand(
                home_selector_id = "home",
                tabs = listOf(RoomTab(selector_id = "tab/photos", label = "Library", icon = "Photos", selected = true)),
            ),
            ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = grid))),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) } }
        val footer = rule.onNodeWithTag("room-glass-footer", useUnmergedTree = true)
        val zoom = rule.onNodeWithTag("photo-zoom-bar", useUnmergedTree = true)
        val before = footer.fetchSemanticsNode().boundsInRoot
        zoom.assertIsNotDisplayed()
        rule.onNodeWithTag("photo-grid-lazy-list").performTouchInput { swipeDown() }
        zoom.assertIsDisplayed()
        assertEquals(before, footer.fetchSemanticsNode().boundsInRoot)
        org.junit.Assert.assertTrue(zoom.fetchSemanticsNode().boundsInRoot.bottom <= before.top)
    }

    @Test
    fun libraryProgressKeepsTheScrolledDateAndRestoresTheLatestCountAtTheNewestRow() {
        var total by mutableStateOf(120)
        val tiles = List(120) { RoomPhotoTile(selector_id = "photo/$it") }
        rule.setContent {
            val grid = RoomPhotoGrid(
                library = true,
                zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL,
                sections = listOf(RoomPhotoSection(date = "July", tiles = tiles)),
                scrubber = RoomPhotoScrubber(total = total),
            )
            val room = Room(
                key = "photos",
                kind = RoomKind.ROOM_KIND_APP_PLACE,
                header_ = RoomHeader(title = "Photos", subtitle = "$total photos"),
                band = RoomBand(
                    home_selector_id = "home",
                    tabs = listOf(RoomTab(selector_id = "tab/photos", label = "Library", icon = "Photos", selected = true)),
                ),
                ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = grid))),
            )
            CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) }
        }
        val list = rule.onNodeWithTag("photo-grid-lazy-list")
        val zoom = rule.onNodeWithTag("photo-zoom-bar", useUnmergedTree = true)
        rule.onNodeWithText("120 photos").assertIsDisplayed()
        list.performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, 600f) }
        rule.onNodeWithText("July").assertIsDisplayed()
        val anchor = rule.onNodeWithTag("photo/99")
        val before = anchor.assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        rule.runOnIdle { total = 135 }
        assertEquals(before, anchor.fetchSemanticsNode().boundsInRoot)
        rule.onNodeWithText("July").assertIsDisplayed()
        zoom.assertIsDisplayed()
        list.performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, -100_000f) }
        rule.onNodeWithText("135 photos").assertIsDisplayed()
        zoom.assertIsNotDisplayed()
    }

    @Test
    fun newestLibraryRowClearsTheMeasuredFloatingBand() {
        val tiles = (0 until 120).map { RoomPhotoTile(selector_id = "photo/$it") }
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(library = true, sections = listOf(RoomPhotoSection(tiles = tiles))),
                    onTap = {},
                    onChange = {},
                    onCanvas = {},
                    modifier = Modifier.fillMaxSize(),
                    footerInset = 112.dp,
                )
            }
        }
        val list = rule.onNodeWithTag("photo-grid-lazy-list").fetchSemanticsNode().boundsInRoot
        val last = rule.onNodeWithTag("photo/119").assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        org.junit.Assert.assertTrue(last.bottom <= list.bottom - with(rule.density) { 112.dp.toPx() })
    }

    @Test
    fun theCloseKeyAndASwipeDownBothCloseTheSlideshow() {
        var closed = 0
        val viewer = RoomPhotoViewer(slideshow = true, count = 3, tile_selector_id = "tile/1")
        val stage = Room(
            key = "photos/slideshow/1",
            kind = RoomKind.ROOM_KIND_STAGE,
            ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = RoomPhotoGrid(viewer = viewer)))),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomView(room = stage, onTap = {}, onChange = {}, onDismissed = { closed++ }) }
        }
        rule.onNodeWithTag("stage-dismiss").performClick()
        rule.runOnIdle { assertEquals(1, closed) }
        rule.onNodeWithTag("photo-viewer-slideshow").performTouchInput { swipeDown() }
        rule.runOnIdle { assertEquals(2, closed) }
    }

    @Test
    fun theHeaderIsOverPhotographsOnlyWhileSomeAreUnderIt() {
        var count by mutableStateOf(4)
        rule.setContent {
            val tiles = (0 until count).map { RoomPhotoTile(selector_id = "tile/$it", thumb = RoomThumb(ref = "$it")) }
            CentraidTheme(dark = false) {
                androidx.compose.runtime.key(count) {
                    PhotoGridCanvas(
                        grid = RoomPhotoGrid(library = true, sections = listOf(RoomPhotoSection(tiles = tiles))),
                        onTap = {},
                        onChange = {},
                        onCanvas = {},
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
        rule.runOnIdle { assertEquals("a few photos", false, PhotoLibraryChrome.underHeader) }
        count = 120
        rule.runOnIdle { assertEquals("the newest of many", true, PhotoLibraryChrome.underHeader) }
        rule.onNodeWithTag("photo-grid-lazy-list").performSemanticsAction(SemanticsActions.ScrollBy) { scrollBy ->
            scrollBy(0f, 100_000f)
        }
        rule.runOnIdle { assertEquals("the oldest of many", false, PhotoLibraryChrome.underHeader) }
    }

    @Test
    fun theDateSkipsAMonthCompletelyHiddenBehindTheHeader() {
        val date = mutableStateOf("")
        val sections = listOf("July", "August").map { month ->
            RoomPhotoSection(
                heading = month,
                date = month,
                tiles = listOf(RoomPhotoTile(selector_id = "tile/$month")),
            )
        }
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(
                    LocalPhotoScrollDate provides date,
                    LocalPhotoHeaderInset provides 84.dp,
                ) {
                    PhotoGridCanvas(
                        grid = RoomPhotoGrid(library = true, zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS, sections = sections),
                        onTap = {},
                        onChange = {},
                        onCanvas = {},
                        modifier = Modifier.height(200.dp),
                    )
                }
            }
        }
        rule.runOnIdle { assertEquals("August", date.value) }
        rule.onNodeWithTag("photo-grid-lazy-list").performSemanticsAction(SemanticsActions.ScrollBy) { scrollBy ->
            scrollBy(0f, 100_000f)
        }
        rule.runOnIdle { assertEquals("July", date.value) }
    }

    @Test
    fun theHeaderIsDarkOnlyOverPhotosThatFillThePage() {
        var zoom by mutableStateOf(RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL)
        val sections = (1..12).map { month ->
            RoomPhotoSection(
                heading = "Month $month",
                date = "Month $month",
                tiles = (0 until 12).map { RoomPhotoTile(selector_id = "tile/$month/$it", thumb = RoomThumb(ref = "$month/$it")) },
            )
        }
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(library = true, zoom = zoom, sections = sections),
                    onTap = {},
                    onChange = {},
                    onCanvas = {},
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        for ((next, dark) in listOf(
            RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL to true,
            RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS to false,
            RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS to false,
            RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL to true,
        )) {
            zoom = next
            rule.waitForIdle()
            assertEquals("$next has photos under its header", true, PhotoLibraryChrome.underHeader)
            assertEquals("$next", dark, PhotoLibraryChrome.overPhotos)
        }
    }

    @Test
    fun holdingALibraryTileStartsSelectionOnceAndNeverOpensTheViewer() {
        val taps = mutableListOf<String>()
        val events = mutableListOf<RoomCanvasEvent>()
        var selecting by mutableStateOf(false)
        val tile = RoomPhotoTile(selector_id = "open/7", thumb = RoomThumb(ref = "photo-7"), a11y_label = "Lake")
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(
                        library = true,
                        selecting = selecting,
                        select_selector_id = "library/pick",
                        sections = listOf(RoomPhotoSection(tiles = listOf(tile.copy(selected = selecting)))),
                    ),
                    onTap = taps::add,
                    onChange = {},
                    onCanvas = { events += it; selecting = true },
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        val cell = rule.onNodeWithTag("open/7").assertIsDisplayed().assertContentDescriptionEquals("Lake")
        cell.performTouchInput { click() }
        rule.runOnIdle { assertEquals(listOf("open/7"), taps) }
        cell.performTouchInput { longClick() }
        cell.assertIsSelected()
        assertFalse(SemanticsActions.OnLongClick in cell.fetchSemanticsNode().config)
        rule.runOnIdle {
            assertEquals(listOf("open/7"), taps)
            assertEquals(
                RoomCanvasEvent(
                    selector_id = "library/pick",
                    photo_run = RoomPhotoRunPicked(photo_ids = listOf("photo-7"), picked = true),
                ),
                events.single(),
            )
        }
    }

    @Test
    fun inPageLongClickSelectsTheSpokenPhotoOnlyWhenTheGridOffersIt() {
        val events = mutableListOf<RoomCanvasEvent>()
        val taps = mutableListOf<String>()
        val tile = RoomPhotoTile(selector_id = "open/video", thumb = RoomThumb(ref = "asset"), a11y_label = "Clip")
        val tiles = listOf(
            tile,
            tile.copy(selector_id = "already", existing = true),
            tile.copy(selector_id = "missing", thumb = null),
            tile.copy(selector_id = "empty", thumb = RoomThumb(ref = "")),
            tile.copy(selector_id = ""),
        )
        var selector by mutableStateOf("album/pick")
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(
                        in_page = true,
                        select_selector_id = selector,
                        sections = listOf(RoomPhotoSection(tiles = tiles)),
                    ),
                    onTap = taps::add,
                    onChange = {},
                    onCanvas = events::add,
                )
            }
        }
        for (id in listOf("already", "missing", "empty", "photo-tile")) {
            assertFalse(SemanticsActions.OnLongClick in rule.onNodeWithTag(id).fetchSemanticsNode().config)
        }
        rule.onNodeWithTag("already").assertIsNotEnabled()
        val cell = rule.onNodeWithTag("open/video").assertContentDescriptionEquals("Clip")
        assertEquals("Select", cell.fetchSemanticsNode().config[SemanticsActions.OnLongClick].label)
        cell.performSemanticsAction(SemanticsActions.OnLongClick)
        rule.runOnIdle {
            assertEquals("album/pick", events.single().selector_id)
            assertEquals(RoomPhotoRunPicked(photo_ids = listOf("asset"), picked = true), events.single().photo_run)
            assertEquals(emptyList<String>(), taps)
            selector = ""
        }
        assertFalse(SemanticsActions.OnLongClick in cell.fetchSemanticsNode().config)
        cell.performTouchInput { click() }
        rule.runOnIdle {
            assertEquals(listOf("open/video"), taps)
            assertEquals(1, events.size)
        }
    }

    @Test
    fun pinchingAndScrollingDoNotOpenOrSelectTiles() {
        val taps = mutableListOf<String>()
        val events = mutableListOf<RoomCanvasEvent>()
        val tiles = (0 until 72).map { RoomPhotoTile(selector_id = "tile/$it", thumb = RoomThumb(ref = "$it")) }
        val grid = RoomPhotoGrid(
            select_selector_id = "pick",
            zoom = RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL,
            sections = listOf(RoomPhotoSection(tiles = tiles)),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(grid, onTap = taps::add, onChange = {}, onCanvas = events::add)
            }
        }
        rule.onNodeWithTag("tile/0").performTouchInput {
            down(0, Offset(width * 0.2f, centerY))
            down(1, Offset(width * 0.8f, centerY))
            moveTo(1, center)
            up(1)
            up(0)
        }
        rule.onNodeWithTag("photo-grid-lazy-list").performTouchInput { swipeUp() }
        rule.runOnIdle {
            assertEquals(emptyList<String>(), taps)
            assertEquals(RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS, events.single().photo_zoom?.zoom)
        }
    }

    @Test
    fun holdingAndDraggingWithoutLiftingSelectsTheWholeRun() {
        var marked by mutableStateOf(emptySet<String>())
        val taps = mutableListOf<String>()
        rule.setContent {
            val tiles = (0 until 6).map {
                RoomPhotoTile(selector_id = "tile/$it", thumb = RoomThumb(ref = "$it"), selected = "$it" in marked)
            }
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(
                        select_selector_id = if (marked.isEmpty()) "photo-grid-select" else "",
                        selecting = marked.isNotEmpty(),
                        sections = listOf(RoomPhotoSection(tiles = tiles)),
                    ),
                    onTap = taps::add,
                    onChange = {},
                    onCanvas = { event ->
                        event.photo_run?.let { marked = if (it.picked) marked + it.photo_ids else marked - it.photo_ids.toSet() }
                    },
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        val first = rule.onNodeWithTag("tile/0").assertIsDisplayed()
        first.performTouchInput {
            down(center)
            advanceEventTime(viewConfiguration.longPressTimeoutMillis + 50)
            moveBy(Offset.Zero)
        }
        rule.runOnIdle { assertEquals(setOf("0"), marked) }
        first.performTouchInput {
            moveBy(Offset(width.toFloat(), 0f))
            moveBy(Offset(width.toFloat(), 0f))
            up()
        }
        rule.runOnIdle {
            assertEquals(emptyList<String>(), taps)
            assertEquals(setOf("0", "1", "2"), marked)
        }
    }

    @Test
    fun aDragMarksThePhotosUnderTheFingerAndASecondOneUnmarksThem() {
        var marked by mutableStateOf(emptySet<String>())
        rule.setContent {
            val tiles = (0 until 120).map {
                RoomPhotoTile(selector_id = "tile/$it", thumb = RoomThumb(ref = "$it"), selected = "$it" in marked)
            }
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(library = true, selecting = true, sections = listOf(RoomPhotoSection(tiles = tiles))),
                    onTap = {},
                    onChange = {},
                    onCanvas = { event ->
                        event.photo_run?.let { marked = if (it.picked) marked + it.photo_ids else marked - it.photo_ids.toSet() }
                    },
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        rule.onNodeWithTag("photo-grid-lazy-list").performSemanticsAction(SemanticsActions.ScrollBy) { scrollBy ->
            scrollBy(0f, 100_000f)
        }
        rule.waitForIdle()
        fun drag(from: String, tilesAcross: Int) = rule.onNodeWithTag(from).assertIsDisplayed().performTouchInput {
            down(center)
            repeat(kotlin.math.abs(tilesAcross)) {
                moveBy(androidx.compose.ui.geometry.Offset(width * tilesAcross.toFloat() / kotlin.math.abs(tilesAcross), 0f))
            }
            up()
        }
        drag("tile/12", 2)
        rule.runOnIdle { assertEquals(setOf("12", "13", "14"), marked) }
        drag("tile/14", -1)
        rule.runOnIdle { assertEquals(setOf("12"), marked) }
        rule.onNodeWithTag("tile/14").performTouchInput {
            down(center)
            moveBy(androidx.compose.ui.geometry.Offset(width.toFloat(), 0f))
            moveBy(androidx.compose.ui.geometry.Offset(-2f * width, height.toFloat()))
            up()
        }
        rule.runOnIdle { assertEquals(setOf("12", "14", "15", "16", "17"), marked) }
    }

    @Test
    fun distantPhotoRowsAreComposedOnlyAfterScrolling() {
        val tiles = (0 until 300).map { index ->
            RoomPhotoTile(
                selector_id = "photo/$index",
                kind = RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_PHOTO,
            )
        }
        rule.setContent {
            CentraidTheme(dark = false) {
                PhotoGridCanvas(
                    grid = RoomPhotoGrid(sections = listOf(RoomPhotoSection(tiles = tiles))),
                    onTap = {},
                    onChange = {},
                    onCanvas = {},
                )
            }
        }

        assert(rule.onAllNodesWithTag("photo/299").fetchSemanticsNodes().isEmpty())
        rule.onNodeWithTag("photo-grid-lazy-list").performSemanticsAction(SemanticsActions.ScrollBy) { scrollBy ->
            scrollBy(0f, 100_000f)
        }
        rule.waitForIdle()
        assert(rule.onAllNodesWithTag("photo/299").fetchSemanticsNodes().isNotEmpty())
    }

    @Test
    fun innerGridPositionSurvivesPushingAndReturningToItsRoomInstance() {
        val tiles = (0 until 300).map { index ->
            RoomPhotoTile(
                selector_id = "photo/$index",
                kind = RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_PHOTO,
            )
        }
        rule.setContent {
            val stateHolder = rememberSaveableStateHolder()
            var detail by remember { mutableStateOf(false) }
            CompositionLocalProvider(
                LocalRoomPhotoContentResolver provides RoomPhotoContentResolver("test-scope") { emptyMap() },
                LocalRoomPhotoGridStateHolder provides stateHolder,
            ) {
                CentraidTheme(dark = false) {
                    Column(Modifier.fillMaxSize()) {
                        if (detail) {
                            Button(onClick = { detail = false }) { Text("Back to photos") }
                        } else {
                            Button(onClick = { detail = true }) { Text("Open detail") }
                            PhotoGridCanvas(
                                grid = RoomPhotoGrid(sections = listOf(RoomPhotoSection(tiles = tiles))),
                                onTap = {},
                                onChange = {},
                                onCanvas = {},
                            )
                        }
                    }
                }
            }
        }

        rule.onNodeWithTag("photo-grid-lazy-list").performSemanticsAction(SemanticsActions.ScrollBy) { scrollBy ->
            scrollBy(0f, 100_000f)
        }
        rule.waitForIdle()
        assert(rule.onAllNodesWithTag("photo/299").fetchSemanticsNodes().isNotEmpty())
        rule.onNodeWithText("Open detail").performClick()
        rule.onNodeWithText("Back to photos").assertIsDisplayed()
        rule.onNodeWithText("Back to photos").performClick()
        rule.waitForIdle()
        assert(rule.onAllNodesWithTag("photo/299").fetchSemanticsNodes().isNotEmpty())
    }

    @Test
    fun stateOwnersKeepCoveredPhotoRoomsAndPruneClosedOnes() {
        val owners = PhotoGridStateOwners()
        owners.register("photos-root", "photos", instance = 1, depth = 0)
        assert(owners.apply(RoomShown(tab = "photos", instance = 2, depth = 1, revision = 1, transition = RoomTransition.ROOM_TRANSITION_PUSH)).isEmpty())
        owners.register("photos-child", "photos", instance = 2, depth = 1)
        assertEquals(listOf("photos-child"), owners.apply(RoomShown(tab = "photos", instance = 1, depth = 0, revision = 2, transition = RoomTransition.ROOM_TRANSITION_POP)))
        assertEquals(1, owners.size())

        for (offset in 0 until 40) {
            val child = 100L + offset
            owners.apply(RoomShown(tab = "photos", instance = child, depth = 1, revision = 1, transition = RoomTransition.ROOM_TRANSITION_PUSH))
            owners.register("photos-child-$offset", "photos", instance = child, depth = 1)
            val removed = owners.apply(RoomShown(tab = "photos", instance = 1, depth = 0, revision = 3L + offset, transition = RoomTransition.ROOM_TRANSITION_POP))
            assertEquals(listOf("photos-child-$offset"), removed)
            assertEquals("only the live stack's photo grids are retained", 1, owners.size())
        }
    }
}
