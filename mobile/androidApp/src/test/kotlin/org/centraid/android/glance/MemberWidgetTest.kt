package org.centraid.android.glance

import android.app.PendingIntent
import android.content.Context
import android.util.AtomicFile
import android.widget.FrameLayout
import android.widget.TextView
import centraid.core.v1.MemberWidgetButton
import centraid.core.v1.MemberWidgetCard
import centraid.core.v1.MemberWidgetLine
import centraid.core.v1.MemberWidgetSize
import centraid.core.v1.MemberWidgetStyle
import org.centraid.android.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class MemberWidgetTest {
    private val context: Context get() = RuntimeEnvironment.getApplication()
    private val card = MemberWidgetCard(
        id = "a",
        size = MemberWidgetSize.MEMBER_WIDGET_SIZE_MEDIUM,
        title = "List",
        open_token = "card",
        button = MemberWidgetButton(token = "open", opens_app = true),
        lines = listOf(
            MemberWidgetLine(
                style = MemberWidgetStyle.MEMBER_WIDGET_STYLE_LIST,
                text = "Reminder",
                detail = "Today",
                spoken = "Reminder due today",
                open_token = "item",
                button = MemberWidgetButton(text = "Done", spoken = "Complete reminder", token = "done"),
            ),
        ),
    )

    @Test
    fun repeatedCopiesAreOnePlacementAndNeverMigrateAcrossOwners() {
        val both = Slots("a", mapOf(1 to "x", 2 to "x", 3 to "y"))
        val file = AtomicFile(File(context.noBackupFilesDir, "test-slots"))
        both.write(file)
        assertEquals(both, Slots.read(file))
        assertEquals(listOf("x", "y"), both.placements().ids)
        assertEquals(listOf("x"), both.retained("a", setOf(2)).placements().ids)
        assertTrue(both.retained("a", emptySet()).ids.isEmpty())
        assertTrue(both.retained("b", setOf(1, 2, 3)).ids.isEmpty())
        assertFalse(both.accepts(1, "b", "x"))
        assertFalse(both.accepts(3, "a", "x"))
        assertFalse(both.accepts(4, "a", "y"))
        val full = Slots("a", (1..32).associateWith { it.toString() })
        assertNull(full.assign(33, "new"))
        assertEquals(32, full.assign(33, "1")?.placements()?.ids?.size)
    }

    @Test
    fun anOpenIntentCannotBeTurnedIntoAWrite() {
        for (open in listOf("card", "item", "open")) {
            assertTrue(card.allows(open, navigation = true))
            assertFalse(card.allows(open, navigation = false))
        }
        assertFalse(card.allows("done", navigation = true))
        assertTrue(card.allows("done", navigation = false))
        for (unknown in listOf("", "former")) {
            assertFalse(card.allows(unknown, navigation = true))
            assertFalse(card.allows(unknown, navigation = false))
        }
    }

    @Test
    fun aReplacementButtonNeverOverwritesTheGestureAlreadyInFlight() {
        fun button(token: String): PendingIntent =
            requireNotNull(MemberWidgets.link(context, 2, "owner", "x", token, "item", false))
        val first = button("first")
        val next = button("next")
        assertTrue(first.isImmutable)
        assertTrue(first.isBroadcast)
        assertEquals("first", shadowOf(first).savedIntent.getStringExtra(MemberWidgets.TOKEN))
        assertEquals("next", shadowOf(next).savedIntent.getStringExtra(MemberWidgets.TOKEN))
        assertNull(MemberWidgets.link(context, 0, "", "", "next", "", false))
    }

    @Test
    fun previewAndPlacedViewsHaveTheSameLabelsAndDistinctControls() {
        for (slot in listOf(0, 17)) {
            val remote = MemberViews.draw(context, card, emptyMap(), "owner", slot)
            val view = remote.apply(context, FrameLayout(context))
            assertEquals("Today", view.findViewById<TextView>(R.id.member_due).text.toString())
            val mark = view.findViewById<android.view.View>(R.id.member_mark)
            assertEquals("Complete reminder", mark.contentDescription)
            assertEquals(slot > 0, mark.isClickable)
            assertEquals("Reminder due today", view.findViewById<android.view.View>(R.id.member_row).contentDescription)
        }
    }

    @Test
    fun aHiddenGoalDoesNotDrawAProgressBar() {
        val hidden = card.copy(
            size = MemberWidgetSize.MEMBER_WIDGET_SIZE_SMALL,
            lines = listOf(MemberWidgetLine(style = MemberWidgetStyle.MEMBER_WIDGET_STYLE_PROGRESS, icon = "Flag")),
        )
        val view = MemberViews.draw(context, hidden, emptyMap(), "", 0).apply(context, FrameLayout(context))
        assertEquals(android.view.View.GONE, view.findViewById<android.view.View>(R.id.member_progress).visibility)
    }
}
