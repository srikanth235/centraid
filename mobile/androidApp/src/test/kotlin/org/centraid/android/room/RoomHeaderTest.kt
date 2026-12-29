package org.centraid.android.room

import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.click
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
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
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomMenuSection
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomText
import org.centraid.android.kit.HeaderKey
import org.centraid.android.kit.KitGeometry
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
    fun aSecondDoneTapDoesNotReopenTheQuickReminderInTheSameRoom() {
        val taps = mutableListOf<String>()
        val capturing = mutableStateOf(true)
        val done = RoomKey(selector_id = "key/done", role = RoomKeyRole.ROOM_KEY_ROLE_ADD, label = "Done", icon = "Check", enabled = true)
        val add = done.copy(selector_id = "key/add", label = "New reminder", icon = "Plus")
        val title = RoomField(selector_id = "field/quick", info_selector_id = "capture/info", text = RoomText(value_ = "Bus"))
        val capture = RoomBlock(form = RoomForm(fields = listOf(title)))
        val lastSave = mutableStateOf<EditorRelease?>(null)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalEditorRelease provides lastSave) {
                    RoomView(
                        room = Room(
                            key = "reminders/inbox/new",
                            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                            header_ = RoomHeader(title = "Inbox", keys = listOf(if (capturing.value) done else add)),
                            ready = RoomReady(blocks = if (capturing.value) listOf(capture) else emptyList()),
                        ),
                        onTap = {
                            taps += it
                            capturing.value = it == add.selector_id
                        },
                        onChange = {},
                    )
                }
            }
        }
        rule.onNodeWithTag(done.selector_id).performTouchInput { click() }
        val release = requireNotNull(lastSave.value) { "Done did not record a touch" }
        val target = rule.onNodeWithTag(add.selector_id).fetchSemanticsNode().boundsInRoot.center
        val elapsed = rule.mainClock.currentTime - release.time
        rule.onNodeWithTag(add.selector_id).performTouchInput {
            advanceEventTime(72)
            click()
        }
        assertEquals("release=$release, then $target after $elapsed", listOf(done.selector_id), taps)
        rule.onNodeWithTag(add.selector_id).performTouchInput { click() }
        assertEquals(listOf(done.selector_id, add.selector_id), taps)
    }

    @Test
    fun aTouchscreenDoubleTapOnSaveStaysOnPeopleWhenTheToolIsUnspecified() {
        val sent = mutableListOf<String>()
        val editing = mutableStateOf(true)
        val add = RoomKey(selector_id = "key/add", role = RoomKeyRole.ROOM_KEY_ROLE_ADD, label = "New person", enabled = true)
        lateinit var view: View
        rule.setContent {
            CentraidTheme(dark = false) {
                view = LocalView.current
                val lastSave = remember { mutableStateOf<EditorRelease?>(null) }
                CompositionLocalProvider(LocalEditorRelease provides lastSave) {
                    key(editing.value) {
                        val explicit = RoomExplicitSave(save_enabled = true, save_selector_id = "form/save", save_label = "Save")
                        val form = RoomBlock(form = RoomForm(explicit = explicit))
                        val room = if (editing.value) {
                            Room(key = "people/new", kind = RoomKind.ROOM_KIND_EDITOR, header_ = RoomHeader(title = "New person"), ready = RoomReady(blocks = listOf(form)))
                        } else {
                            Room(key = "people", kind = RoomKind.ROOM_KIND_APP_PLACE, header_ = RoomHeader(title = "People", keys = listOf(add)), ready = RoomReady())
                        }
                        RoomView(room, onTap = { sent += it; editing.value = false }, onChange = {})
                    }
                }
            }
        }
        val point = rule.onNodeWithTag("form/save").fetchSemanticsNode().boundsInRoot.center
        val at = SystemClock.uptimeMillis()
        fun tap(start: Long) = rule.runOnIdle {
            for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
                val event = MotionEvent.obtain(start, if (action == MotionEvent.ACTION_DOWN) start else start + 70, action, point.x, point.y, 0)
                event.source = InputDevice.SOURCE_TOUCHSCREEN
                view.dispatchTouchEvent(event)
                event.recycle()
            }
        }
        tap(at)
        assertTrue(rule.onNodeWithTag(add.selector_id).fetchSemanticsNode().boundsInRoot.contains(point))
        tap(at + 142)
        rule.waitForIdle()
        assertEquals(listOf("form/save"), sent)
        tap(at + 500)
        rule.waitForIdle()
        assertEquals(listOf("form/save", "key/add"), sent)
    }

    @Test
    fun aSecondSaveTapDoesNotOpenTheAddKey() {
        val sent = returnFromEditor()
        repeatSave()
        assertEquals(listOf("save"), sent)
        repeatSave()
        assertEquals(listOf("save", "key/add"), sent)
    }

    @Test
    fun aSecondSaveTapDoesNotOpenTheAddMenu() {
        val choice = RoomMenuItem(selector_id = "new", label = "New payment", enabled = true)
        val sent = returnFromEditor(menu = RoomMenu(sections = listOf(RoomMenuSection(items = listOf(choice)))))
        repeatSave()
        rule.onNodeWithText(choice.label).assertDoesNotExist()
        rule.onNodeWithTag("key/add").performSemanticsAction(SemanticsActions.OnClick)
        rule.onNodeWithText(choice.label).performClick()
        assertEquals(listOf("save", "new"), sent)
    }

    @Test
    fun aSecondSaveTapDoesNotReopenEditButALaterTapWorks() {
        val sent = returnFromEditor(edit = true)
        repeatSave("key/edit")
        assertEquals(listOf("save"), sent)
        rule.onNodeWithTag("key/edit").performTouchInput { click() }
        assertEquals(listOf("save", "key/edit"), sent)
    }

    @OptIn(androidx.compose.ui.test.ExperimentalTestApi::class, androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun anAccessibleAddAndAKeyboardAddRemainImmediateAfterSave() {
        lateinit var input: InputModeManager
        val sent = returnFromEditor { input = it }
        val add = rule.onNodeWithTag("key/add")
        add.performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("save", "key/add"), sent)
        rule.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        add.performSemanticsAction(SemanticsActions.RequestFocus)
        add.assertIsFocused().performKeyInput { pressKey(Key.Enter) }
        rule.waitForIdle()
        assertEquals(listOf("save", "key/add", "key/add"), sent)
    }

    @Test
    fun aDifferentTouchRemainsImmediateAfterSave() {
        val sent = returnFromEditor()
        rule.onNodeWithTag("key/add").performTouchInput { click(Offset(5.dp.toPx(), centerY)) }
        assertEquals(listOf("save", "key/add"), sent)
    }

    @Test
    fun anIntentionalAddAfterTheDoubleTapWindowWorks() {
        val sent = returnFromEditor()
        rule.onNodeWithTag("key/add").performTouchInput {
            advanceEventTime(500)
            click()
        }
        assertEquals(listOf("save", "key/add"), sent)
    }

    private fun repeatSave(tag: String = "key/add") {
        rule.onNodeWithTag(tag).performTouchInput {
            advanceEventTime(160)
            click(Offset(width - 20.dp.toPx(), centerY))
        }
    }

    private fun returnFromEditor(
        edit: Boolean = false,
        menu: RoomMenu? = null,
        inputMode: (InputModeManager) -> Unit = {},
    ): List<String> {
        val sent = mutableListOf<String>()
        val editing = mutableStateOf(true)
        val button = RoomKey(
            selector_id = if (edit) "key/edit" else "key/add",
            role = if (edit) RoomKeyRole.ROOM_KEY_ROLE_WORD else RoomKeyRole.ROOM_KEY_ROLE_ADD,
            label = if (edit) "Edit" else "Add",
            enabled = true,
            menu = menu,
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                inputMode(LocalInputModeManager.current)
                val lastSave = remember { mutableStateOf<EditorRelease?>(null) }
                CompositionLocalProvider(LocalEditorRelease provides lastSave, LocalSaveInHeader provides editing.value) {
                    key(editing.value) {
                        if (editing.value) {
                            RoomSheetHeader(
                                "Payment",
                                RoomExplicitSave(save_enabled = true, save_selector_id = "save", save_label = "Save"),
                                "back",
                                onTap = {
                                    sent += it
                                    editing.value = false
                                },
                            )
                        } else {
                            Box(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp), Alignment.CenterEnd) {
                                RoomKeyButton(button) { sent += it }
                            }
                        }
                    }
                }
            }
        }
        rule.onNodeWithTag("save").performTouchInput { click(Offset(width - 20.dp.toPx(), centerY)) }
        return sent
    }

    @Test
    fun anAddKeyWithAMenuOpensItAndSendsTheChoice() {
        val sent = mutableListOf<String>()
        val file = RoomMenuItem(selector_id = "add/picture", label = "Choose a file", enabled = true)
        val key = RoomKey(
            selector_id = "header/add",
            role = RoomKeyRole.ROOM_KEY_ROLE_ADD,
            icon = "Plus",
            label = "Add a photo or video",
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
