package dev.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsActions
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoTileKind
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomTransition
import dev.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.Assert.assertEquals
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class PhotoGridLazyTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun distantPhotoRowsAreComposedOnlyAfterScrolling() {
        val tiles = (0 until 300).map { index ->
            RoomPhotoTile(
                selector_id = "photo/$index",
                kind = RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_PHOTO,
                aspect_milli = 1000,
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
                aspect_milli = 1000,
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
