package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import centraid.core.v1.Envelope
import centraid.core.v1.Response
import centraid.core.v1.Room
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomResponse
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomWall
import kotlinx.coroutines.test.runTest
import org.centraid.android.theme.CentraidTheme
import org.centraid.core.CoreOutcome
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FillPageTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun aWallThatAsksNowAsksOnceAndAgainOnlyWhenTheCoreSaysSo() {
        val taps = mutableListOf<String>()
        val unlock = RoomAction(selector_id = "wall/unlock", label = "Unlock", enabled = true)
        var wall by mutableStateOf(RoomWall(unlock = unlock, ask_now = true))
        rule.setContent { CentraidTheme(dark = false) { RoomWallBlock(wall, taps::add) } }
        rule.waitForIdle()
        assertEquals(listOf("wall/unlock"), taps)
        wall = wall.copy(title = "Couldn't check")
        rule.waitForIdle()
        wall = wall.copy(ask_now = false)
        rule.waitForIdle()
        assertEquals(listOf("wall/unlock"), taps)
    }

    @Test
    fun thePageOverAnotherAppDrawsItsOwnTabAndPassesOnTheRest() = runTest {
        val shown = listOf(
            RoomShown(tab = "fill", instance = 7, room = Room(key = "fill/1")),
            RoomShown(tab = "home", instance = 8, room = Room(key = "home")),
        )
        val client = RoomClient({ CoreOutcome.Answered(Envelope(response = Response(room = RoomResponse(shown = shown)))) }, this)
        val passed = mutableListOf<RoomShown>()
        client.showsOnly("fill") { passed += it }
        client.open("fill/1", tab = "fill", root = true)
        assertEquals(setOf("fill"), client.tabs.value.keys)
        assertEquals(listOf("home"), passed.map { it.tab })
    }
}
