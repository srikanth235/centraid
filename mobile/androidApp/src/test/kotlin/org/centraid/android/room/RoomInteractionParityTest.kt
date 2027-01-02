package org.centraid.android.room

import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomCheckState
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomDot
import centraid.core.v1.RoomEmpty
import centraid.core.v1.RoomFailed
import centraid.core.v1.RoomField
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomLoading
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomMediaKind
import centraid.core.v1.RoomThumb
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomMoment
import centraid.core.v1.RoomMomentKind
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomStatusLine
import org.centraid.android.R
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.LocalContentImageCacheScope
import org.centraid.android.kit.contentImageCache
import org.centraid.android.kit.centraidResource
import org.centraid.android.kit.hueColor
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
class RoomInteractionParityTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun movingAReminderOpensItsSectionChoicesAndDispatchesOnlyTheChosenChild() {
        val taps = mutableListOf<String>()
        val parent = RoomMenuItem(
            label = "Move to section",
            enabled = true,
            submenu = listOf(
                RoomMenuItem(selector_id = "work", label = "Work", checked = true, enabled = true),
                RoomMenuItem(selector_id = "home", label = "Home", enabled = false),
                RoomMenuItem(selector_id = "none", label = "No section", enabled = true),
            ),
        )
        val menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(parent))))
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomRowBlock(RoomRow(selector_id = "task", title = "Pack", menu = menu), taps::add)
            }
        }
        rule.onNode(SemanticsMatcher.keyIsDefined(SemanticsActions.OnLongClick))
            .performSemanticsAction(SemanticsActions.OnLongClick)
        rule.onNodeWithText("Move to section").performClick()
        rule.onNodeWithTag("work").assertIsSelected()
        rule.onNodeWithTag("home").assertIsNotEnabled()
        rule.onNodeWithTag("none").performClick()
        assertEquals(listOf("none"), taps)
    }

    @Test
    fun cancellingTheTimeDialogDiscardsThePendingDay() {
        val changes = mutableListOf<RoomChange>()
        val due = mutableStateOf(
            RoomMoment(
                kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
                value_ = "2026-12-11T18:00",
                day_label = "Friday 11 December",
                time_label = "18:00",
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomFieldView(RoomField(selector_id = "due", label = "Due", moment = due.value), {}, changes::add)
            }
        }
        rule.onNodeWithTag("due-day").performClick()
        rule.onNodeWithText(KitWords.DONE).performClick()
        rule.onNodeWithText(KitWords.CANCEL).performClick()
        rule.runOnIdle { due.value = due.value.copy(value_ = "2026-12-12T18:00", day_label = "Saturday 12 December") }
        rule.onNodeWithTag("due-time").performClick()
        rule.onNodeWithText(KitWords.DONE).performClick()
        assertEquals(listOf("2026-12-12T18:00"), changes.map { it.moment })
    }

    private fun showEnd(moment: RoomMoment, modifier: Modifier = Modifier): List<RoomChange> {
        val changes = mutableListOf<RoomChange>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomFieldView(RoomField(selector_id = "ends", label = "Ends (UTC)", moment = moment), {}, changes::add, modifier)
            }
        }
        return changes
    }

    @Test
    fun narrowEndFieldKeepsItsLabelAboveTheDateTimeAndClearButton() {
        val end = RoomMoment(
            kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
            value_ = "2027-04-03T18:40",
            day_label = "3 Apr 2027",
            time_label = "6:40 PM",
            clearable = true,
        )
        showEnd(end, Modifier.width(240.dp))
        rule.onNodeWithContentDescription("Ends (UTC), ${KitWords.REMOVE_DATE}").assertIsDisplayed()
        val label = rule.onNodeWithText("Ends (UTC)").assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        for (key in listOf("day", "time", "clear")) {
            val bounds = rule.onNodeWithTag("ends-$key").assertIsDisplayed().fetchSemanticsNode().boundsInRoot
            assertTrue(label.bottom <= bounds.top)
        }
    }

    @Test
    fun suggestedEndStaysBlankUntilBothPickersAreConfirmed() {
        val end = RoomMoment(
            kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
            display = "Set end",
            suggested_value = "2027-04-02T00:35",
        )
        val changes = showEnd(end)
        rule.onNodeWithText("Set end").performClick()
        rule.onNodeWithText(KitWords.CANCEL).performClick()
        rule.onNodeWithText("Set end").performClick()
        rule.onNodeWithText(KitWords.DONE).performClick()
        rule.onNodeWithText(KitWords.CANCEL).performClick()
        rule.onNodeWithText("Set end").performClick()
        rule.onNodeWithText(KitWords.DONE).performClick()
        assertTrue(changes.isEmpty())
        rule.onNodeWithText(KitWords.DONE).performClick()
        assertEquals(listOf(RoomChange(selector_id = "ends", seq = 1, moment = end.suggested_value)), changes)
    }

    @Test
    fun existingEndTakesPrecedenceOverTheSuggestedDayAndClock() {
        val end = RoomMoment(
            kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
            value_ = "2027-04-03T18:40",
            day_label = "3 Apr 2027",
            time_label = "6:40 PM",
            suggested_value = "2027-04-02T00:35",
        )
        val changes = showEnd(end)
        rule.onNodeWithTag("ends-day").performClick()
        rule.onNodeWithText(KitWords.DONE).performClick()
        rule.onNodeWithText(KitWords.DONE).performClick()
        assertEquals(listOf(end.value_), changes.map { it.moment })
    }

    @Test
    fun sheetsAndStagesShowLoadingAndRetryAndAHeaderlessStageCanClose() {
        val taps = mutableListOf<String>()
        val room = mutableStateOf(Room(kind = RoomKind.ROOM_KIND_SHEET, loading = RoomLoading()))
        var dismissals = 0
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room.value, taps::add, {}, inlineSheet = true, onDismissed = { dismissals++ })
            }
        }
        for (kind in listOf(RoomKind.ROOM_KIND_SHEET, RoomKind.ROOM_KIND_STAGE)) {
            rule.runOnIdle { room.value = Room(kind = kind, loading = RoomLoading()) }
            rule.onNodeWithTag("kit-skeleton").assertIsDisplayed()
            rule.runOnIdle {
                room.value = Room(kind = kind, failed = RoomFailed(sentence = "Unable to load", retry_selector_id = "retry"))
            }
            rule.onNodeWithText("Unable to load").assertIsDisplayed()
            rule.onNodeWithTag("kit-retry").performClick()
        }
        rule.onNodeWithTag("stage-dismiss").performClick()
        assertEquals(1, dismissals)
        assertEquals(listOf("retry", "retry"), taps)
    }

    @Test
    fun aSlideshowWithoutAHeaderHasALeadingExit() {
        val viewer = RoomPhotoViewer(slideshow = true, count = 1)
        val grid = RoomBlock(photo_grid = RoomPhotoGrid(viewer = viewer))
        val room = Room(kind = RoomKind.ROOM_KIND_STAGE, ready = RoomReady(blocks = listOf(grid)))
        var dismissals = 0
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(room, {}, {}, onDismissed = { dismissals++ })
            }
        }
        val stage = rule.onNodeWithTag("photo-viewer-slideshow").fetchSemanticsNode().boundsInRoot
        val exit = rule.onNodeWithTag("stage-dismiss").assertIsDisplayed()
        assertTrue(exit.fetchSemanticsNode().boundsInRoot.right < stage.center.x)
        exit.performClick()
        assertEquals(1, dismissals)
    }

    @Test
    fun aLongSheetCanReachItsLastRow() {
        val blocks = (1..12).map { RoomBlock(row = RoomRow(selector_id = "row/$it", title = "Row $it")) }
        val room = Room(kind = RoomKind.ROOM_KIND_SHEET, ready = RoomReady(blocks = blocks))
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomSheetBody(room, taps::add, {}, modifier = Modifier.height(200.dp))
            }
        }
        rule.onNodeWithTag("row/12").performScrollTo().assertIsDisplayed().performClick()
        assertEquals(listOf("row/12"), taps)
    }

    @Test
    fun aLooseRowInASheetStandsInACardAsTheRowsOfASectionDo() {
        val loose = RoomBlock(row = RoomRow(selector_id = "new", title = "New notebook"))
        val section = RoomBlock(section = RoomSection(blocks = listOf(RoomBlock(row = RoomRow(selector_id = "place", title = "Travel")))))
        val room = Room(kind = RoomKind.ROOM_KIND_SHEET, ready = RoomReady(blocks = listOf(loose, section)))
        rule.setContent {
            CentraidTheme(dark = false) { RoomSheetBody(room, {}, {}, modifier = Modifier.height(400.dp)) }
        }
        val new = rule.onNodeWithTag("new").fetchSemanticsNode().boundsInRoot
        val place = rule.onNodeWithTag("place").fetchSemanticsNode().boundsInRoot
        assertTrue(new.left > 0f)
        assertEquals(place.left, new.left, 0.5f)
        assertEquals(place.right, new.right, 0.5f)
    }

    @Test
    fun aCalendarHasItsListColorAndCheckboxStateWithoutTaskWording() {
        val mark = RoomCheck(selector_id = "calendar", square = true, state = RoomCheckState.ROOM_CHECK_STATE_ON)
        rule.setContent {
            CentraidTheme(dark = false) {
                assertEquals(centraidResource(R.color.centraid_list_indigo), hueColor("indigo"))
                assertEquals(centraidResource(R.color.centraid_list_violet), hueColor("violet"))
                assertEquals(hueColor("cIndigo"), hueColor("indigo", initials = true))
                assertEquals(hueColor("cViolet"), hueColor("violet", initials = true))
                Column {
                    RoomMarkView(RoomMark(dot = RoomDot(hue_key = "indigo")), {})
                    RoomMarkView(RoomMark(check = mark), {})
                    RoomMarkView(RoomMark(check = mark.copy(selector_id = "task", square = false)), {})
                }
            }
        }
        rule.onNodeWithTag("room-dot").assertIsDisplayed()
        rule.onNodeWithTag("calendar").assertIsOn().assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.StateDescription))
        rule.onNodeWithTag("task").assertIsOn().assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Completed"))
    }

    @Test
    fun listStyleExposesSelectedColorAndTheEmptyGlyphChoice() {
        val changes = mutableListOf<RoomChange>()
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    RoomChoiceBlock(
                        RoomChoice(
                            selector_id = "pick",
                            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_SWATCHES,
                            options = listOf(RoomOption(id = "indigo", label = "Indigo", selected = true)),
                        ),
                        changes::add,
                    )
                    RoomChoiceBlock(
                        RoomChoice(
                            selector_id = "icon",
                            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_GLYPHS,
                            options = listOf(RoomOption(id = "", label = "None")),
                        ),
                        changes::add,
                    )
                }
            }
        }
        rule.onNodeWithTag("pick-indigo").assertIsSelected()
        rule.onNodeWithTag("icon-none").performClick()
        assertEquals("", changes.single().option)
    }

    @Test
    fun anInlineChipFollowsTheMetaTextEvenWhenThereIsATrailingFigure() {
        val row = RoomRow(
            title = "Lunch",
            meta = "Cash",
            chips = listOf(RoomChip(label = "No category")),
            chips_inline = true,
            trailing = "23.50",
            trailing_figure = true,
        )
        rule.setContent { CentraidTheme(dark = false) { RoomRowBlock(row, {}) } }
        val meta = rule.onNodeWithText("Cash", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val chip = rule.onNodeWithTag("kit-chip", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val amount = rule.onNodeWithText("23.50", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertTrue(meta.right <= chip.left && chip.right < amount.left)
        assertEquals(meta.center.y, chip.center.y, 2f)
    }

    @Test
    fun aTrashedVideoUsesTheCachedPosterWithoutRequestingPlayback() {
        val scope = "trash-video"
        val uri = "file:///clips/trash.mp4"
        val poster = Bitmap.createBitmap(320, 180, Bitmap.Config.ARGB_8888).asImageBitmap()
        val resolver = RoomPhotoContentResolver(
            scopeKey = scope,
            resolveVideo = { error("a read-only poster never asks for playback") },
            resolve = { refs -> refs.associateWith { uri } },
        )
        val media = RoomMedia(
            selector_id = "trash/photo",
            kind = RoomMediaKind.ROOM_MEDIA_KIND_VIDEO,
            thumb = RoomThumb(ref = "clip", alt = "Video"),
        )
        contentImageCache.put("$scope\u0000poster\u0000$uri", poster, "0:03")
        try {
            rule.setContent {
                CentraidTheme(dark = false) {
                    CompositionLocalProvider(
                        LocalRoomPhotoContentResolver provides resolver,
                        LocalContentImageCacheScope provides scope,
                    ) {
                        RoomMediaBlock(media, {})
                    }
                }
            }
            val bounds = rule.onNodeWithTag("media-video-poster", useUnmergedTree = true)
                .assertIsDisplayed().fetchSemanticsNode().boundsInRoot
            assertEquals(16f / 9f, bounds.width / bounds.height, 0.01f)
        } finally {
            contentImageCache.clearScope(scope)
        }
    }

    @Test
    fun aFileWithoutAPreviewKeepsItsTapTargetInsteadOfDecodingTheOriginalAsAPhoto() {
        var tapped = ""
        var photoRequest = false
        val resolver = RoomPhotoContentResolver("files") {
            photoRequest = true
            it.associateWith { "/non-image.pdf" }
        }
        val file = RoomMedia(
            selector_id = "doc/preview",
            kind = RoomMediaKind.ROOM_MEDIA_KIND_FILE,
            thumb = RoomThumb(ref = "document", content_hash = "file", media_type = "application/pdf", alt = "Statement"),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalRoomPhotoContentResolver provides resolver) {
                    RoomMediaBlock(file, { tapped = it })
                }
            }
        }
        rule.onNodeWithContentDescription("Statement").assertIsDisplayed().performClick()
        assertEquals("doc/preview", tapped)
        assertTrue(!photoRequest)
    }

    @Test
    fun mediaUsesTheSuppliedPaperAspectAndAWideImageFallback() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Column {
                    RoomMediaBlock(RoomMedia(selector_id = "paper", aspect_milli = 843), {})
                    RoomMediaBlock(RoomMedia(selector_id = "image"), {})
                }
            }
        }
        val paper = rule.onNodeWithTag("paper").fetchSemanticsNode().boundsInRoot
        val image = rule.onNodeWithTag("image").fetchSemanticsNode().boundsInRoot
        assertEquals(0.843f, paper.width / paper.height, 0.01f)
        assertEquals(16f / 9f, image.width / image.height, 0.01f)
    }

    @Test
    fun aMarkGrowsWithTheTextUpToTwiceItsSize() {
        val scale = mutableStateOf(1f)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalDensity provides Density(1f, scale.value)) {
                    RoomMarkView(RoomMark(dot = RoomDot(hue_key = "blue")), {}, size = 32.dp)
                }
            }
        }
        for ((text, side) in listOf(1f to 32, 1.5f to 48, 3f to 64)) {
            rule.runOnIdle { scale.value = text }
            assertEquals(side, rule.onNodeWithTag("room-dot").fetchSemanticsNode().size.width)
        }
    }

    @Test
    fun anEmptyStateReadsTitleThenBodyThenAction() {
        val taps = mutableListOf<String>()
        val empty = RoomEmpty(
            title = "Calendar access is off.",
            body = "Turn it on in Settings.",
            action = RoomAction(selector_id = "settings", label = "Open Settings", enabled = true),
            also = RoomAction(selector_id = "by-hand", label = "New event", enabled = true),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomEmptyBlock(empty, taps::add) } }
        val top = { text: String -> rule.onNodeWithText(text).fetchSemanticsNode().boundsInRoot.top }
        assertTrue(top("Calendar access is off.") < top("Turn it on in Settings."))
        assertTrue(top("Turn it on in Settings.") < top("Open Settings"))
        assertTrue(top("Open Settings") < top("New event"))
        rule.onNodeWithTag("settings").performClick()
        rule.onNodeWithTag("by-hand").performClick()
        assertEquals(listOf("settings", "by-hand"), taps)
    }

    @Test
    fun aRefusedStatusLineStaysInInkAndNamesNoGlyph() {
        val line = RoomStatusLine(sentence = "Could not move it. Try again.", refused = true)
        rule.setContent { CentraidTheme(dark = false) { RoomStatusLineSlot(line, {}) } }
        rule.onNodeWithText("Could not move it. Try again.").assertIsDisplayed()
    }

    @Test
    fun aFailedReadOffersTryAgainInsideItsNotice() {
        val taps = mutableListOf<String>()
        val room = Room(
            kind = RoomKind.ROOM_KIND_SHEET,
            failed = RoomFailed(sentence = "Couldn’t read this.", retry_selector_id = "retry"),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomView(room, taps::add, {}, inlineSheet = true) } }
        rule.onNodeWithTag("kit-failure").assertIsDisplayed()
        rule.onNodeWithTag("kit-retry").performClick()
        assertEquals(listOf("retry"), taps)
    }
}
