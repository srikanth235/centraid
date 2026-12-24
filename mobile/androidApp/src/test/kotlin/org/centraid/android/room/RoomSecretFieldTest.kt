package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomSecret
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RoomSecretFieldTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun emptyWriteOnlyAcknowledgementDoesNotClearInputOrResetSequence() {
        val input = WriteOnlySecretInput(initialAcceptedSeq = 3)
        val first = input.edit()
        assertEquals(4L, first)
        input.acknowledge(4L)
        input.acknowledge(3L) // reordered stale frame
        assertEquals(5L, input.edit())
        input.acknowledge(0L) // empty Rust secret values are not hydration
        assertEquals(6L, input.edit())
    }

    private val field = "locker/sealed/password"

    private fun form(secret: RoomSecret, onTap: (String) -> Unit = {}, onChange: (RoomChange) -> Unit = {}) {
        rule.setContent {
            CentraidTheme(dark = false) {
                RoomFormBlock(
                    form = RoomForm(fields = listOf(RoomField(selector_id = field, label = "Password", secret = secret))),
                    onTap = onTap,
                    onChange = onChange,
                )
            }
        }
    }

    private fun input() = rule.onNodeWithTag("$field-secret-input").fetchSemanticsNode().config

    private fun drawn(): String = input()[SemanticsProperties.EditableText].text

    @Test
    fun aTypedSecretIsHiddenUntilItsOwnShowKeyIsTapped() {
        val changes = mutableListOf<RoomChange>()
        form(RoomSecret(), onChange = changes::add)
        assertEquals(0, rule.onAllNodesWithTag("$field-sight").fetchSemanticsNodes().size)

        rule.onNodeWithTag("$field-secret-input").performTextInput("made-up")
        rule.waitForIdle()
        assertEquals("made-up", changes.last().text)
        assertFalse(drawn().contains("made-up"))
        assertTrue(input().contains(SemanticsProperties.Password))

        rule.onNodeWithTag("$field-sight").performClick()
        assertTrue(drawn().contains("made-up"))
    }

    @Test
    fun aSavedSecretOffersOnlyToBeTakenAway() {
        val taps = mutableListOf<String>()
        form(RoomSecret(clear_selector_id = "$field/clear"), onTap = taps::add)
        rule.onNodeWithTag("$field/clear").performClick()
        assertEquals(listOf("$field/clear"), taps)
    }

    @Test
    fun rustsTextIsTakenOnceAndHiddenWhenTheAppLeaves() {
        val sight = SecretSight(lines = false)
        val input = WriteOnlySecretInput(initialAcceptedSeq = 2)
        val drawn = RoomSecret(value_ = "made-up", rev = 3, shown = true, accepted_seq = 2)
        assertNull(sight.take(RoomSecret(rev = 3, accepted_seq = 2), input))
        assertEquals("made-up", sight.take(drawn, input))
        assertTrue(sight.shown)
        assertNull(sight.take(drawn, input))
        sight.left("made-up")
        assertFalse(sight.shown)

        val lines = SecretSight(lines = true)
        assertTrue(lines.shown)
        lines.left("one\ntwo")
        assertFalse(lines.shown)
    }
}
