package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.centerLeft
import androidx.compose.ui.test.click
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.core.view.drawToBitmap
import androidx.compose.ui.platform.LocalView
import android.view.View
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.onAllNodesWithText
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
import centraid.core.v1.RoomEmpty
import org.centraid.android.kit.KitGeometry
import centraid.core.v1.RoomAutosavePhase
import centraid.core.v1.RoomAutosave
import centraid.core.v1.Room
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomCheckState
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSelection
import centraid.core.v1.RoomTab
import centraid.core.v1.RoomWall
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomMoment
import centraid.core.v1.RoomMomentKind
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomNoteEdited
import centraid.core.v1.RoomNoteEditor
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoInfo
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomSearch
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomPlace
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomTags
import centraid.core.v1.RoomRichLine
import centraid.core.v1.RoomRichLineKind
import centraid.core.v1.RoomRichSpan
import centraid.core.v1.RoomRichSpanKind
import centraid.core.v1.RoomText
import centraid.core.v1.RoomStatusLine
import org.centraid.android.kit.KitRowAction
import org.centraid.android.kit.KitSwipeRow
import org.centraid.android.kit.Surface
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
class QaRegressionTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun normalPhotoViewingKeepsItsImageVisibleAcrossInfoRoundTrip() {
        var details by mutableStateOf(false)
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    room = Room(
                        key = "photos/photo/fixture", kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                        ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = RoomPhotoGrid(viewer = RoomPhotoViewer(
                            title = "Today", current = RoomMedia(), owns_chrome = true,
                            info = RoomPhotoInfo(), details_open = details,
                        ))))),
                    ),
                    onTap = {}, onChange = {}, modifier = Modifier.height(600.dp),
                )
            }
        }
        fun assertStageFits() {
            rule.onNodeWithTag("photo-viewer-stage").assertIsDisplayed()
            val stage = rule.onNodeWithTag("photo-viewer-stage").fetchSemanticsNode().boundsInRoot
            val room = rule.onNodeWithTag("room-photos/photo/fixture").fetchSemanticsNode().boundsInRoot
            assertTrue("photo has a usable height", stage.height > 200f)
            assertTrue("stage fits its viewport", stage.bottom <= room.bottom)
        }
        assertStageFits()
        rule.runOnIdle { details = true }
        assertStageFits()
        rule.runOnIdle { details = false }
        assertStageFits()
    }

    @Test
    fun notePillsAndChecklistUseTheCoreActions() {
        val taps = mutableListOf<String>()
        val line = RoomRichLine(
            kind = RoomRichLineKind.ROOM_RICH_LINE_KIND_CHECK, toggle_selector_id = "check/0", a11y_label = "Pack",
            spans = listOf(
                RoomRichSpan(text = "Pack "),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_LINK, text = "Itinerary", hue_key = "docs", selector_id = "link/doc"),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_MISSING, text = "Unwritten", selector_id = "missing/1"),
                RoomRichSpan(kind = RoomRichSpanKind.ROOM_RICH_SPAN_KIND_TRASHED, text = "Old plan"),
            ),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomRichText(listOf(line), taps::add) } }
        rule.onNodeWithTag("check/0").assertHasClickAction().performClick()
        rule.onNodeWithTag("link/doc", useUnmergedTree = true).assertHasClickAction().performClick()
        rule.onNodeWithTag("missing/1", useUnmergedTree = true).assertHasClickAction().performClick()
        rule.onNodeWithText("Old plan", useUnmergedTree = true).assertHasNoClickAction()
        assertEquals(listOf("check/0", "link/doc", "missing/1"), taps)
    }

    @Test
    fun reenteringPlainProseDoesNotRestoreSuggestionsForThePreviousCaret() {
        val body = "Read #Juniper before dinner "
        val editor = RoomNoteEditor(
            selector_id = "editor", title = "Garden", body = body,
            rich = listOf(RoomRichLine(spans = listOf(RoomRichSpan(text = body)))),
        )
        var shown by mutableStateOf(editor)
        val queries = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                NoteEditorCanvas(shown, {}, {}, { event ->
                    event.note_trigger?.let { trigger ->
                        queries += trigger.trigger + trigger.query
                        // Keep the last result visible to simulate a delayed reply to dismissal.
                        if (trigger.trigger == "#") {
                            shown = editor.copy(suggest = RoomNoteMentionSuggest(
                                trigger = "#", query = trigger.query,
                                candidates = listOf(RoomNoteMentionCandidate(selector_id = "pick/juniper", title = "#Juniper")),
                            ))
                        }
                    }
                })
            }
        }
        rule.onNodeWithTag("editor-rendered").performClick()
        val text = rule.onNodeWithTag("editor-body")
        text.assertIsFocused().performTextInputSelection(TextRange(8))
        rule.onNodeWithTag("note-suggest-list").assertIsDisplayed()
        rule.onNodeWithTag("editor-title").performClick()
        rule.onNodeWithTag("editor-rendered").performClick()
        text.assertIsFocused()
        rule.onNodeWithTag("note-suggest-list").assertDoesNotExist()
        assertEquals(listOf("#Ju", ""), queries)
        text.performTextInputSelection(TextRange(8))
        rule.onNodeWithTag("note-suggest-list").assertIsDisplayed()
    }

    @Test
    fun noteTagsFollowTheTitleAndTheRenderedBodyCanBeEdited() {
        val edits = mutableListOf<String>()
        val editor = RoomNoteEditor(
            selector_id = "editor", title = "Trip", body = "Pack",
            tags = RoomTags(chips = listOf(RoomChip(label = "travel", remove_selector_id = "tag/remove"))),
            rich = listOf(RoomRichLine(spans = listOf(RoomRichSpan(text = "Pack")))),
        )
        rule.setContent {
            CentraidTheme(dark = false) { NoteEditorCanvas(editor, {}, {}, { it.note_edit?.let { edit -> edits.add(edit.body) } }) }
        }
        val title = rule.onNodeWithTag("editor-title").fetchSemanticsNode().boundsInRoot
        val tags = rule.onNodeWithTag("note-editor-tags").fetchSemanticsNode().boundsInRoot
        val body = rule.onNodeWithTag("editor-rendered").fetchSemanticsNode().boundsInRoot
        assertTrue(title.bottom <= tags.top)
        assertTrue(tags.bottom <= body.top)
        rule.onNodeWithTag("editor-rendered").performClick()
        rule.onNodeWithTag("editor-body").performTextInput(" more")
        assertEquals("Pack more", edits.last())
    }

    @Test
    fun aKeyAndAnEmptyCardInASectionStandOnThePagesEdge() {
        val gutter = with(rule.density) { KitGeometry.GUTTER.toPx() }
        val section = RoomSection(
            heading = "Albums",
            blocks = listOf(
                RoomBlock(empty = RoomEmpty(title = "Group photos into albums", action = RoomAction(selector_id = "new", label = "New album", enabled = true))),
                RoomBlock(actions = RoomActions(actions = listOf(RoomAction(selector_id = "connect", label = "Connect", enabled = true, primary = true)))),
            ),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomSectionBlock(section, onTap = {}, onChange = {}) } }
        val empty = rule.onNodeWithTag("block-empty").fetchSemanticsNode().boundsInRoot
        val key = rule.onNodeWithTag("connect").fetchSemanticsNode().boundsInRoot
        assertEquals(gutter, key.left, 1f)
        assertEquals(gutter + with(rule.density) { 20.dp.toPx() }, empty.left, 1f)
    }

    @Test
    fun aNoteThatWasNotSavedSaysSoOnce() {
        val editor = RoomNoteEditor(
            selector_id = "editor", title = "Trip", body = "Pack",
            autosave = RoomAutosave(phase = RoomAutosavePhase.ROOM_AUTOSAVE_PHASE_REFUSED, label = "Not saved", refused = true),
        )
        val room = Room(
            key = "note", kind = RoomKind.ROOM_KIND_EDITOR, header_ = RoomHeader(),
            ready = RoomReady(blocks = listOf(RoomBlock(note_editor = editor))),
        )
        rule.setContent { CentraidTheme(dark = false) { RoomView(room, onTap = {}, onChange = {}) } }
        rule.onAllNodesWithText("Not saved").assertCountEquals(1)
        rule.onNodeWithTag("note-autosave-strip").assertDoesNotExist()
    }

    @Test
    fun aTapWritesWhereTheDrawnNoteWasTapped() {
        val edits = mutableListOf<String>()
        val lines = listOf("Pack a hat", "Lemons", "Book the ferry")
        val editor = RoomNoteEditor(
            selector_id = "editor", title = "Trip", body = "Pack a hat\n- **Lemons**\nBook the ferry",
            rich = lines.mapIndexed { line, text -> RoomRichLine(source_line = line, spans = listOf(RoomRichSpan(text = text))) },
        )
        rule.setContent {
            CentraidTheme(dark = false) { NoteEditorCanvas(editor, {}, {}, { it.note_edit?.let { edit -> edits.add(edit.body) } }) }
        }
        rule.onNodeWithText("Lemons", useUnmergedTree = true).performTouchInput { click(centerLeft) }
        rule.onNodeWithTag("editor-body").performTextInput("six ")
        assertEquals("Pack a hat\n- **six Lemons**\nBook the ferry", edits.last())
    }

    @Test
    fun nextGoesFromTheTitleToTheStartOfTheText() {
        val edits = mutableListOf<RoomNoteEdited>()
        val editor = RoomNoteEditor(
            selector_id = "editor", title = "", body = "Pack",
            rich = listOf(RoomRichLine(spans = listOf(RoomRichSpan(text = "Pack")))),
        )
        rule.setContent {
            CentraidTheme(dark = false) { NoteEditorCanvas(editor, {}, {}, { it.note_edit?.let(edits::add) }) }
        }
        rule.onNodeWithTag("editor-title").performTextInput("Trip\nto Lisbon")
        assertEquals("Trip to Lisbon", edits.last().title)
        rule.onNodeWithTag("editor-title").performImeAction()
        rule.waitForIdle()
        rule.mainClock.advanceTimeBy(NOTE_LULL_MS + 100L)
        rule.onNodeWithTag("editor-body").assertIsFocused().performTextInput("Now ")
        assertEquals("Now Pack", edits.last().body)
    }

    @Test
    fun aLongInboxKeepsTheBlankCaptureRowVisibleWhenTheKeyboardShrinksThePage() {
        var keyboard by mutableStateOf(0.dp)
        val capture = RoomBlock(form = RoomForm(fields = listOf(
            RoomField(
                selector_id = "field/quick",
                hint = "Add a reminder",
                focused = true,
                info_selector_id = "capture/info",
                preview = RoomGlyph(icon = "CheckCircle"),
                text = RoomText(submit_selector_id = "capture/return"),
            ),
            RoomField(selector_id = "field/capture_notes", hint = "Notes", text = RoomText()),
        )))
        var rowCount by mutableStateOf(24)
        val rows = (1..29).map { index ->
            RoomBlock(row = RoomRow(selector_id = "inbox-task/$index", title = "Existing reminder $index"))
        }
        fun inbox() = Room(
            key = "reminders/inbox",
            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
            hue_key = "reminders",
            header_ = RoomHeader(title = "Inbox"),
            band = RoomBand(home_selector_id = "band/home", more_selector_id = "band/more"),
            ready = RoomReady(blocks = listOf(
                RoomBlock(section = RoomSection(selector_id = "section/inbox", blocks = rows.take(rowCount) + capture)),
            )),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.height(732.dp)) {
                    RoomView(room = inbox(), onTap = {}, onChange = {}, modifier = Modifier.weight(1f))
                    Box(Modifier.fillMaxWidth().height(keyboard).testTag("keyboard"))
                }
            }
        }
        rule.waitForIdle()
        rule.runOnIdle { keyboard = 296.dp }
        for (count in 24..29) {
            rule.runOnIdle { rowCount = count }
            rule.waitForIdle()
            val title = rule.onNodeWithTag("field/quick").fetchSemanticsNode().boundsInRoot
            val notes = rule.onNodeWithTag("field/capture_notes").fetchSemanticsNode().boundsInRoot
            val footer = rule.onNodeWithTag("room-glass-footer").fetchSemanticsNode().boundsInRoot
            assertTrue("the empty title stays visible at $count rows", title.height > 0f && title.bottom <= footer.top)
            assertTrue("Notes stays above the footer at $count rows", notes.height > 0f && notes.bottom <= footer.top)
        }
    }


    @Test
    fun focusedCaptureRevealsItsDuePreviewTogetherWithTheInput() {
        var showUndo by mutableStateOf(true)
        var typed by mutableStateOf("")
        var acceptedSeq by mutableStateOf(0L)
        var dueDates by mutableStateOf(emptyList<String>())
        var savedTitles by mutableStateOf(emptyList<String>())
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.height(891.dp)) {
                    RoomView(
                        room = Room(
                            key = "reminders/inbox",
                            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                            hue_key = "reminders",
                            header_ = RoomHeader(
                                title = "Inbox",
                                back = RoomBack(label = "Reminders", selector_id = "back/reminders"),
                                keys = listOf(RoomKey(selector_id = "key/done", role = RoomKeyRole.ROOM_KEY_ROLE_ADD, icon = "Check", label = "Done", enabled = true)),
                            ),
                            band = RoomBand(
                                home_selector_id = "band/home",
                                more_selector_id = "band/more",
                                tabs = listOf(RoomTab(selector_id = "tab/reminders", label = "Reminders", icon = "Check", selected = true)),
                            ),
                            status_line = if (showUndo) RoomStatusLine(sentence = "Reminder added", action_label = "Undo", action_selector_id = "undo") else null,
                            restore = RoomPlace(anchor_selector_id = "section/capture"),
                            ready = RoomReady(blocks = listOf(
                                RoomBlock(section = RoomSection(
                                    selector_id = "section/inbox",
                                    blocks = (1..14).map { index -> RoomBlock(row = RoomRow(
                                        selector_id = "inbox-task/$index",
                                        title = "Existing reminder $index",
                                        mark = RoomMark(check = RoomCheck(
                                            selector_id = "inbox-task/$index/check",
                                            state = RoomCheckState.ROOM_CHECK_STATE_OFF,
                                        )),
                                    )) },
                                )),
                                RoomBlock(section = RoomSection(
                                    selector_id = "section/capture",
                                    blocks = listOf(RoomBlock(form = RoomForm(fields = listOf(RoomField(
                                        selector_id = "field/quick",
                                        hint = "Add a reminder",
                                        focused = true,
                                        note = if (typed.contains("tomorrow", ignoreCase = true)) "Saved as “Errand”. No alert" else "",
                                        info_selector_id = "capture/info",
                                        info_label = "Reminder details",
                                        preview = RoomGlyph(icon = "CheckCircle", hue_key = "slate"),
                                        text = RoomText(
                                            value_ = typed,
                                            accepted_seq = acceptedSeq,
                                            submit_selector_id = "capture/return",
                                            read_words = listOf("tomorrow").filter(typed::contains),
                                            chips = listOf(RoomChip(label = "Tomorrow", icon = "Calendar", remove_selector_id = "typed/day/keep", remove_label = "Keep “tomorrow” as words"))
                                                .filter { typed.contains("tomorrow") },
                                        ),
                                    ), RoomField(
                                        selector_id = "field/capture_notes",
                                        hint = "Notes",
                                        text = RoomText(),
                                    ))))),
                                )),
                            )),
                        ),
                        onTap = { selector ->
                            taps += selector
                            when (selector) {
                                "capture/return" -> if (typed.isNotBlank()) {
                                    dueDates = dueDates + if (typed.contains("tomorrow", ignoreCase = true)) "Tomorrow" else ""
                                    savedTitles = savedTitles + typed.replace(Regex("\\s+tomorrow$", RegexOption.IGNORE_CASE), "").trim()
                                    typed = ""
                                }
                                "key/done" -> if (typed.isNotBlank()) {
                                    savedTitles = savedTitles + typed.replace(Regex("\\s+tomorrow$", RegexOption.IGNORE_CASE), "").trim()
                                    typed = ""
                                }
                            }
                        },
                        onChange = { change ->
                            if (change.selector_id == "field/quick") {
                                typed = change.text.orEmpty()
                                acceptedSeq = change.seq
                            }
                        },
                        modifier = Modifier.weight(1f),
                    )
                    Box(Modifier.fillMaxWidth().height(220.dp).testTag("ime-keyboard"))
                }
            }
        }
        rule.onNodeWithTag("capture/info").assertHasClickAction().performClick()
        rule.onNodeWithTag("field/quick-input").performClick().performTextInput("Cedar errand tomorrow")
        rule.onNodeWithTag("field/quick-note").assertIsDisplayed()
        val previewWithUndo = rule.onNodeWithTag("field/quick-note").fetchSemanticsNode().boundsInRoot
        val fieldWithUndo = rule.onNodeWithTag("field/quick").fetchSemanticsNode().boundsInRoot
        val footerWithUndo = rule.onNodeWithTag("room-glass-footer").fetchSemanticsNode().boundsInRoot
        assertTrue("focused row stays above the real Inbox footer with Undo", fieldWithUndo.bottom <= footerWithUndo.top)
        assertTrue(rule.onNodeWithTag("field/capture_notes").fetchSemanticsNode().boundsInRoot.bottom <= footerWithUndo.top)
        assertTrue("due preview stays above the real Inbox footer with Undo", previewWithUndo.bottom <= footerWithUndo.top)
        rule.onNodeWithTag("typed/day/keep").assertContentDescriptionEquals("Keep “tomorrow” as words").assertHeightIsAtLeast(48.dp).performClick()
        assertTrue(taps.contains("typed/day/keep"))
        rule.onNodeWithTag("field/quick-input").performImeAction()
        rule.waitForIdle()
        rule.onNodeWithTag("field/quick-input").assertIsDisplayed()
        val notes = rule.onNodeWithTag("field/capture_notes").fetchSemanticsNode()
        assertTrue("Notes stays inside the visible list after Next", notes.boundsInRoot.height >= notes.size.height - 1f)
        showUndo = false
        rule.waitForIdle()
        rule.onNodeWithTag("field/quick-input").performTextInput("Follow up tomorrow")
        rule.onNodeWithTag("field/quick-note").assertIsDisplayed()
        val previewWithoutUndo = rule.onNodeWithTag("field/quick-note").fetchSemanticsNode().boundsInRoot
        val fieldWithoutUndo = rule.onNodeWithTag("field/quick").fetchSemanticsNode().boundsInRoot
        val footerWithoutUndo = rule.onNodeWithTag("room-glass-footer").fetchSemanticsNode().boundsInRoot
        assertTrue("focused row stays above the real Inbox footer after Undo clears", fieldWithoutUndo.bottom <= footerWithoutUndo.top)
        assertTrue("due preview stays above the real Inbox footer after Undo clears", previewWithoutUndo.bottom <= footerWithoutUndo.top)
        rule.onNodeWithTag("key/done").assertHasClickAction().performClick()
        assertEquals(listOf("Cedar errand", "Follow up"), savedTitles)
        assertEquals(listOf("Tomorrow"), dueDates)
        assertTrue("details, Return and Done keep their selector routes", taps.containsAll(listOf("capture/info", "capture/return", "key/done")))
    }

    @Test
    fun reminderDueControlsShowOnlyAvailableValues() {
        var due by mutableStateOf(RoomMoment(
            kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY,
            display = "None",
        ))
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomFieldView(RoomField(selector_id = "field/due", label = "Due", moment = due), {}, {})
            }
        }
        rule.onNodeWithText("None").assertIsDisplayed()
        rule.onNodeWithTag("field/due-time").assertDoesNotExist()
        rule.runOnIdle { due = due.copy(value_ = "2026-12-11", day_label = "Friday 11 December") }
        rule.onNodeWithText("Friday 11 December").assertIsDisplayed()
        rule.onNodeWithTag("field/due-time").assertDoesNotExist()
        rule.runOnIdle {
            due = due.copy(
                kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
                value_ = "2026-12-11T18:00",
                time_label = "18:00",
            )
        }
        rule.onNodeWithTag("field/due-time").assertHasClickAction().assertIsDisplayed()
        rule.onNodeWithText("18:00").assertIsDisplayed()
    }

    @Test
    fun rowActionsDoNotEnlargeTheUnswipedForeground() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Box(Modifier.height(400.dp)) {
                    KitSwipeRow(listOf(KitRowAction("trash", "Move to trash", KitRowAction.Tone.Red, onPress = {})), Modifier.testTag("swipe")) {
                        Box(Modifier.fillMaxWidth().height(48.dp).background(Surface.card).testTag("foreground"))
                    }
                }
            }
        }
        val row = rule.onNodeWithTag("swipe").fetchSemanticsNode().boundsInRoot
        val foreground = rule.onNodeWithTag("foreground", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertEquals(foreground.height, row.height, 0.5f)
    }

    @Test
    fun appBandExposesTheSameSelectorsItDispatches() {
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomBandSlot(RoomBand(home_selector_id = "band/home", more_selector_id = "band/more", tabs = listOf(
                    RoomTab(selector_id = "tab/notes", label = "Notes", icon = "FileText"),
                )), taps::add)
            }
        }
        rule.onNodeWithTag("band/home").performClick()
        rule.onNodeWithTag("tab/notes").performClick()
        rule.onNodeWithTag("band/more").performClick()
        assertEquals(listOf("band/home", "tab/notes", "band/more"), taps)
    }

    @Test
    fun rootAddHasAFilledInkSurface() {
        lateinit var composeView: View
        rule.setContent {
            composeView = LocalView.current
            CentraidTheme(dark = false) {
                RoomView(Room(key = "people", kind = RoomKind.ROOM_KIND_APP_PLACE,
                    header_ = RoomHeader(title = "People", keys = listOf(RoomKey(selector_id = "key/add", role = RoomKeyRole.ROOM_KEY_ROLE_ADD, icon = "Plus", label = "Add person", enabled = true))),
                    ready = RoomReady()), onTap = {}, onChange = {})
            }
        }
        val bounds = rule.onNodeWithTag("key/add").fetchSemanticsNode().boundsInRoot
        val image = rule.runOnIdle { composeView.drawToBitmap() }
        val pixel = Color(image.getPixel((bounds.left + bounds.width * 0.3f).toInt(), (bounds.top + bounds.height * 0.3f).toInt()))
        assertTrue("Add is filled, not an outline", pixel.red < 0.3f && pixel.green < 0.3f && pixel.blue < 0.3f)
    }

    @Test
    fun aLockedLockerBandDoesNotExposeASelectedPlace() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    room = Room(
                        key = "locker",
                        kind = RoomKind.ROOM_KIND_APP_PLACE,
                        hue_key = "locker",
                        secure = true,
                        ready = RoomReady(blocks = listOf(RoomBlock(wall = RoomWall()))),
                        band = RoomBand(
                            home_selector_id = "band/home",
                            tabs = listOf(RoomTab(selector_id = "locker-items", label = "Items", selected = true)),
                        ),
                    ),
                    onTap = {},
                    onChange = {},
                )
            }
        }
        val spoken = rule.onNodeWithTag("locker-items").fetchSemanticsNode().config[SemanticsProperties.ContentDescription]
        assertEquals(listOf("Items"), spoken)
    }

    @Test
    fun reminderCompletionControlNamesTheTaskAndItsState() {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomView(
                    Room(
                        key = "reminders/inbox",
                        kind = RoomKind.ROOM_KIND_APP_PLACE,
                        hue_key = "reminders",
                        ready = RoomReady(blocks = listOf(RoomBlock(row = RoomRow(
                            selector_id = "task/one",
                            title = "Pay rent",
                            mark = RoomMark(check = RoomCheck(
                                selector_id = "task/one/done",
                                state = RoomCheckState.ROOM_CHECK_STATE_OFF,
                            )),
                        )))),
                    ),
                    onTap = {},
                    onChange = {},
                )
            }
        }
        val semantics = rule.onNodeWithTag("task/one/done").fetchSemanticsNode().config
        assertEquals(listOf("Pay rent"), semantics[SemanticsProperties.ContentDescription])
        assertEquals("Not completed", semantics[SemanticsProperties.StateDescription])
    }

    @Test
    fun appRootBackLeavesPhotoSelectionBeforeReturningHome() {
        val root = Room(
            kind = RoomKind.ROOM_KIND_APP_PLACE,
            band = RoomBand(home_selector_id = "band/home"),
        )
        assertEquals("band/home", appRoomBackSelector(root))
        assertEquals(null, appRoomBackSelector(Room(band = RoomBand())))
        val pushed = root.copy(header_ = RoomHeader(back = RoomBack(selector_id = "back")))
        assertEquals("back", appRoomBackSelector(pushed))
        assertEquals(
            "selection/done",
            appRoomBackSelector(root.copy(selection = RoomSelection(on = true, done_selector_id = "selection/done"))),
        )
    }

    @Test
    fun backClosesWhatIsOpenOnThePageBeforeItLeavesThePage() {
        val page = Room(header_ = RoomHeader(back = RoomBack(selector_id = "back")))
        val searching = page.copy(search = RoomSearch(open_ = true, close_selector_id = "search/close"))
        assertEquals("search/close", appRoomBackSelector(searching))
        assertEquals("back", appRoomBackSelector(page.copy(search = RoomSearch(close_selector_id = "search/close"))))

        val viewer = RoomPhotoViewer(details_open = true, info = RoomPhotoInfo(), current = RoomMedia(selector_id = "photo/one"))
        fun photo(viewer: RoomPhotoViewer) =
            page.copy(ready = RoomReady(blocks = listOf(RoomBlock(photo_grid = RoomPhotoGrid(viewer = viewer)))))
        assertEquals("photo/one", appRoomBackSelector(photo(viewer)))
        assertEquals("back", appRoomBackSelector(photo(viewer.copy(details_open = false))))
    }
}
