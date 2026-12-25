package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomConfirm
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class SystemBackTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val tapped = mutableListOf<String>()
    private var dismissed = 0

    private val form = RoomBlock(
        form = RoomForm(
            explicit = RoomExplicitSave(cancel_selector_id = "form/cancel", save_selector_id = "form/save", dirty = true),
        ),
    )

    private fun show(room: Room) {
        rule.setContent {
            CentraidTheme {
                RoomView(room = room, onTap = { tapped += it }, onChange = {}, onDismissed = { dismissed++ })
            }
        }
        rule.waitForIdle()
    }

    private fun back() {
        rule.runOnUiThread {
            val dialog = ShadowDialog.getLatestDialog()?.takeIf { it.isShowing } as ComponentDialog?
            (dialog?.onBackPressedDispatcher ?: rule.activity.onBackPressedDispatcher).onBackPressed()
        }
        rule.waitForIdle()
    }

    @Test
    fun backOnAFullPageFormTapsItsCancel() {
        show(
            Room(
                kind = RoomKind.ROOM_KIND_EDITOR,
                header_ = RoomHeader(title = "New transaction"),
                band = RoomBand(home_selector_id = "band/home"),
                ready = RoomReady(blocks = listOf(form)),
            ),
        )
        back()
        assertEquals(listOf("form/cancel"), tapped)
        assertEquals(false, rule.activity.isFinishing)
    }

    @Test
    fun backOnAPageFormPrefersTheHeaderBack() {
        show(
            Room(
                kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                header_ = RoomHeader(title = "Rename", back = RoomBack(label = "Money", selector_id = "back")),
                ready = RoomReady(blocks = listOf(form)),
            ),
        )
        back()
        assertEquals(listOf("back"), tapped)
    }

    @Test
    fun backOnASheetFormTapsItsCancelRatherThanDismissing() {
        show(
            Room(
                kind = RoomKind.ROOM_KIND_SHEET,
                header_ = RoomHeader(title = "New album"),
                ready = RoomReady(blocks = listOf(form)),
            ),
        )
        back()
        assertEquals(listOf("form/cancel"), tapped)
        assertEquals(0, dismissed)
    }

    @Test
    fun backOnTheDiscardQuestionDismissesItWhichKeepsEditing() {
        show(
            Room(
                kind = RoomKind.ROOM_KIND_SHEET,
                header_ = RoomHeader(title = "Discard changes?"),
                ready = RoomReady(
                    blocks = listOf(
                        RoomBlock(confirm = RoomConfirm(confirm_selector_id = "discard", cancel_selector_id = "keep")),
                    ),
                ),
            ),
        )
        back()
        assertEquals(emptyList<String>(), tapped)
        assertEquals(1, dismissed)
    }
}
