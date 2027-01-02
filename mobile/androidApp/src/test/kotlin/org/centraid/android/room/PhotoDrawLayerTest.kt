package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomPhotoDrawTool
import centraid.core.v1.RoomPhotoDrawing
import centraid.core.v1.RoomPhotoDrawn
import centraid.core.v1.RoomPhotoMark
import centraid.core.v1.RoomPhotoStage
import centraid.core.v1.RoomPhotoStroke
import centraid.core.v1.RoomPhotoWords
import centraid.core.v1.RoomThumb
import kotlin.math.abs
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
class PhotoDrawLayerTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val sent = mutableListOf<RoomPhotoDrawn?>()
    private val taps = mutableListOf<String>()
    private val pen = RoomPhotoMark(rgb = 0xd93a2b, opacity_percent = 100, stroke = RoomPhotoStroke(width = 80))
    private val words = RoomPhotoMark(
        id = "7", rgb = 0xffffff, opacity_percent = 100, words = RoomPhotoWords(text = "Sea", x = 5000, y = 5000, size = 1000),
        selected = true, a11y_label = "White text: Sea", selector_id = "mark/7",
        remove = RoomAction(selector_id = "remove", label = "Remove", icon = "X", enabled = true),
    )

    private fun show(tool: RoomPhotoDrawTool, marks: List<RoomPhotoMark> = emptyList()) {
        val crop = RoomPhotoCrop(
            selector_id = "stage", photo = RoomThumb(alt = "Beach"), finished_aspect_milli = 1000,
            crop_w_milli = 1000, crop_h_milli = 1000, stage = RoomPhotoStage.ROOM_PHOTO_STAGE_DRAW,
            drawing = RoomPhotoDrawing(marks = marks, tool = tool, pen = pen),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomBlockView(
                    RoomBlock(photo_crop = crop), onTap = taps::add, onChange = {},
                    onCanvas = { event: RoomCanvasEvent -> if (event.photo_drawn != null) sent += event.photo_drawn },
                    modifier = Modifier.size(400.dp),
                )
            }
        }
    }

    private fun near(wanted: Int, got: Int?) = assertTrue("$wanted, $got", abs(wanted - (got ?: 0)) < 120)

    @Test
    fun aPenSendsOneLineInSharesOfThePhotoAndATapADot() {
        show(RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_PEN)
        rule.onNodeWithTag("stage").performTouchInput {
            down(center)
            moveBy(Offset(0f, 60f))
            moveBy(Offset(0f, 60f))
            up()
        }
        val line = sent.single()?.draw?.points.orEmpty()
        near(5000, line.first())
        near(5000, line[1])
        near(5000, line[line.size - 2])
        assertTrue(line.last() > 6000)
        rule.onNodeWithTag("stage").performTouchInput { click(center) }
        assertEquals(2, sent.last()?.draw?.points?.size)
    }

    @Test
    fun aChosenMarkMovesByADragAndGrowsByItsCorner() {
        show(RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_TEXT, listOf(words))
        rule.onNodeWithTag("stage").performTouchInput {
            down(center)
            moveBy(Offset(-100f, 0f))
            up()
        }
        val moved = sent.single()?.move
        assertEquals("7", moved?.mark_id)
        near(5000, moved?.y)
        assertTrue((moved?.x ?: 0) < 4600)

        rule.waitForIdle()
        rule.mainClock.advanceTimeBy(1_000)
        rule.waitForIdle()
        val box = rule.onNodeWithTag("mark/7").fetchSemanticsNode().boundsInRoot
        val stage = rule.onNodeWithTag("stage").fetchSemanticsNode().boundsInRoot
        rule.onNodeWithTag("stage").performTouchInput {
            down(box.bottomRight - stage.topLeft)
            moveBy(Offset(60f, 60f))
            up()
        }
        assertTrue("$box $stage $sent", (sent.last()?.resize?.size ?: 0) > 1000)
        rule.onNodeWithTag("remove").performTouchInput { click() }
        assertEquals(listOf("remove"), taps)
    }

    @Test
    fun theTextToolPutsWordsWhereItIsTapped() {
        show(RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_TEXT)
        rule.onNodeWithTag("stage").performTouchInput { click(center) }
        val tap = sent.single()?.tap
        assertEquals("", tap?.mark_id)
        near(5000, tap?.x)
        near(5000, tap?.y)
    }
}
