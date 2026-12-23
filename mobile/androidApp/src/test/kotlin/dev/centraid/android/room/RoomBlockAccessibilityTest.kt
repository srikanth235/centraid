package dev.centraid.android.room

import org.junit.Assert.assertEquals
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.semantics.SemanticsActions
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFactKind
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomTrash
import centraid.core.v1.RoomTrashRow
import dev.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomBlockAccessibilityTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun factAndTrashActionsNameTheMemberItemAndAction() {
        val room = centraid.core.v1.Room(
            kind = RoomKind.ROOM_KIND_SYSTEM_PLACE,
            key = "locker/item/example",
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(
                        facts = RoomFacts(
                            facts = listOf(
                                RoomFact(
                                    label = "Bank PIN",
                                    kind = RoomFactKind.ROOM_FACT_KIND_SECRET,
                                    copy_selector_id = "facts/copy-pin",
                                    reveal_selector_id = "facts/reveal-pin",
                                    sealed_ = true,
                                ),
                            ),
                        ),
                    ),
                    RoomBlock(
                        trash = RoomTrash(
                            rows = listOf(
                                RoomTrashRow(
                                    title = "Old draft",
                                    restore_selector_id = "trash/restore-draft",
                                    purge_selector_id = "trash/purge-draft",
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) { RoomView(room = room, onTap = {}, onChange = {}) }
        }

        rule.onNodeWithTag("facts/copy-pin").assertContentDescriptionEquals("Copy Bank PIN")
        rule.onNodeWithTag("facts/reveal-pin").assertContentDescriptionEquals("Reveal Bank PIN")
        rule.onNodeWithTag("trash/restore-draft").assertTextEquals("Restore")
        val spoken = rule.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CustomActions))
            .fetchSemanticsNodes()
            .flatMap { it.config[SemanticsActions.CustomActions] }
            .map { it.label }
        assertEquals(listOf("Restore", "Delete forever"), spoken)
    }
}
