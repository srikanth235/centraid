package org.centraid.android.glance

import android.app.PendingIntent
import android.content.Intent
import android.net.Uri
import android.view.View
import android.widget.FrameLayout
import androidx.core.content.pm.ShortcutManagerCompat
import org.centraid.android.R
import org.centraid.design.KitWords
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class GlanceSnapshotTest {
    @Test
    fun parsesD6WidgetTodaySnapshot() {
        val json = """
            {
              "v": 1,
              "title": "Today",
              "day": "2026-11-26",
              "summary": "1 event · 1 task",
              "owner_vault_id": "vault/one",
              "quick_add_url": "centraid://open/task/new?owner_vault_id=vault%2Fone",
              "lines": [
                {"text": "Lunch with Ana", "url": "centraid://open/event/e1", "kind": "event"},
                {"text": "Pay bill", "url": "centraid://open/task/t1", "kind": "task"}
              ]
            }
        """.trimIndent()
        val parsed = GlanceSnapshot.parse(json)
        assertNotNull(parsed)
        assertEquals("Today", parsed!!.title)
        assertEquals("2026-11-26", parsed.day)
        assertEquals("1 event · 1 task", parsed.summary)
        assertEquals("centraid://open/task/new?owner_vault_id=vault%2Fone", parsed.quickAddUrl)
        assertEquals(2, parsed.lines.size)
        assertEquals("centraid://open/event/e1", parsed.lines[0].url)
        assertEquals("task", parsed.lines[1].kind)
    }

    @Test
    fun upNextUsesStartTimesAndDoesNotOpenExpiredItems() {
        val snapshot = GlanceSnapshot.parse(
            """
            {
              "v":1,"refresh_after_ms":3000,
              "lines":[
                {"text":"Holiday","all_day":true,"at_ms":0,"url":"centraid://open/event/holiday"},
                {"text":"Past","at_ms":1000},
                {"text":"Meeting","at_ms":2000,"time":"12:00","url":"centraid://open/event/meeting"}
              ],
              "tomorrow_label":"Tomorrow","tomorrow":[{"text":"Call","time":"10:00"}],
              "reminders":[{"text":"Ship","time":"13:00"}],"reminder_count":6,"reminder_summary":"6 today"
            }
            """.trimIndent(),
        )!!
        assertEquals(listOf("Holiday", "Meeting"), snapshot.upcoming(1000L).map { it.text })
        assertEquals("12:00", snapshot.next(1000L)?.time)
        assertEquals("centraid://open/event/meeting", snapshot.next(1000L)?.url)
        assertEquals(2000L, snapshot.nextRefresh(1000L))
        assertEquals("Holiday", snapshot.next(2000L)?.text)
        assertEquals(3000L, snapshot.nextRefresh(2000L))
        assertEquals("Tomorrow", snapshot.tomorrowLabel)
        assertEquals("Call", snapshot.tomorrow.single().text)
        assertEquals("Ship", snapshot.reminders.single().text)
        assertEquals(6, snapshot.reminderCount)
        assertEquals("6 today", snapshot.reminderSummary)
        assertNull(snapshot.next(3000L))
        assertNull(snapshot.nextRefresh(3000L))
        val context = RuntimeEnvironment.getApplication()
        UpNextWidget.Draw.small(context, snapshot, now = 3000L)
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(snapshot.lines.first().url), context, org.centraid.android.MainActivity::class.java)
        assertNull(
            PendingIntent.getActivity(
                context, GlanceWidgets.SLOT_UP_NEXT, intent,
                PendingIntent.FLAG_NO_CREATE or PendingIntent.FLAG_IMMUTABLE,
            ),
        )
    }

    @Test
    fun emptyBadgesAndLocationsStayHiddenWhenRustSendsNull() {
        val snapshot = requireNotNull(GlanceSnapshot.parse(
            """
            {"v":1,"title":"Today","reminder_count":5,"reminder_overdue":null,"reminder_starred":null,
             "lines":[{"text":"Meeting","place":null},{"text":"Walk","place":"Park"}]}
            """.trimIndent(),
        ))
        val context = RuntimeEnvironment.getApplication()
        val reminders = RemindersWidget.Draw.small(context, snapshot, 0L).apply(context, FrameLayout(context))
        assertEquals(View.VISIBLE, reminders.findViewById<View>(R.id.glance_count).visibility)
        assertEquals(View.GONE, reminders.findViewById<View>(R.id.glance_overdue).visibility)
        assertEquals(View.GONE, reminders.findViewById<View>(R.id.glance_flagged).visibility)
        val today = UpNextWidget.Draw.small(context, snapshot, 0L).apply(context, FrameLayout(context))
        assertEquals(View.GONE, today.findViewById<View>(R.id.glance_place).visibility)
        assertEquals("Today Meeting", today.contentDescription.toString())
        assertEquals("Park", snapshot.lines.last().place)
    }

    @Test
    fun quickAddRejectsOwnerMismatch() {
        val snapshot = GlanceSnapshot.parse(
            """{"v":1,"owner_vault_id":"vault-a","quick_add_url":"centraid://open/task/new?owner_vault_id=vault-b"}""",
        )!!
        assertNull(snapshot.quickAddUrl)
    }

    @Test
    fun rejectsWrongVersionOrMalformedJson() {
        assertNull(GlanceSnapshot.parse("""{"v": 2, "title": "Today"}"""))
        assertNull(GlanceSnapshot.parse("""{"version": 1, "state": "ready"}"""))
        assertNull(GlanceSnapshot.parse("not json"))
    }

    @Test
    fun staleStateUsesOnlyTheCoreSentenceAtTheEndExclusiveRefreshTime() {
        val snapshot = GlanceSnapshot.parse(
            """{"v":1,"title":"Today","day":"","summary":"1 event","refresh_after_ms":500,"stale_sentence":"Refresh Centraid","lines":[]}""",
        )!!
        assertEquals(false, snapshot.stale(499L))
        assertEquals(true, snapshot.stale(500L))
        assertEquals("Refresh Centraid", snapshot.staleSentence)
    }

    @Test
    fun remindersWidgetUsesCoreProvidedOwnerBoundQuickAddUrl() {
        val context = RuntimeEnvironment.getApplication()
        val url = "centraid://open/task/new?owner_vault_id=vault%2Fone"
        val snapshot = GlanceSnapshot.parse(
            """{"v":1,"title":"Today","day":"","summary":"","owner_vault_id":"vault/one","quick_add_url":"$url","lines":[]}""",
        )!!

        RemindersWidget.Draw.wide(context, snapshot, now = 0L)

        val intent = PendingIntent.getActivity(
            context,
            GlanceWidgets.SLOT_ADD,
            Intent(Intent.ACTION_VIEW, Uri.parse(url), context, org.centraid.android.MainActivity::class.java),
            PendingIntent.FLAG_NO_CREATE or PendingIntent.FLAG_IMMUTABLE,
        )
        assertNotNull(intent)
        assertEquals(url, shadowOf(intent!!).savedIntent.dataString)
    }

    @Test
    fun launcherQuickAddUsesOnlyTheOwnerBoundCoreUrlAndRustLabel() {
        val context = RuntimeEnvironment.getApplication()
        val url = "centraid://open/task/new?owner_vault_id=vault%2Fone"
        val snapshot = GlanceSnapshot.parse(
            """{"v":1,"title":"Today","owner_vault_id":"vault/one","quick_add_url":"$url","lines":[]}""",
        )!!

        QuickAddShortcut.refresh(context, snapshot)

        val shortcut = ShortcutManagerCompat.getDynamicShortcuts(context)
            .single { it.id == QuickAddShortcut.ID }
        assertEquals(KitWords.REMINDERS_QUICK_ADD, shortcut.shortLabel.toString())
        assertEquals(url, shortcut.intent.dataString)
    }

    @Test
    fun launcherQuickAddIsRemovedForMissingOrUnboundSnapshot() {
        val context = RuntimeEnvironment.getApplication()
        val bound = GlanceSnapshot.parse(
            """{"v":1,"owner_vault_id":"vault-a","quick_add_url":"centraid://open/task/new?owner_vault_id=vault-a"}""",
        )!!
        QuickAddShortcut.refresh(context, bound)
        assertTrue(ShortcutManagerCompat.getDynamicShortcuts(context).any { it.id == QuickAddShortcut.ID })

        val unbound = GlanceSnapshot.parse(
            """{"v":1,"owner_vault_id":"vault-a","quick_add_url":"centraid://open/task/new"}""",
        )!!
        QuickAddShortcut.refresh(context, unbound)
        assertFalse(ShortcutManagerCompat.getDynamicShortcuts(context).any { it.id == QuickAddShortcut.ID })

        QuickAddShortcut.refresh(context, bound)
        QuickAddShortcut.refresh(context, null)
        assertFalse(ShortcutManagerCompat.getDynamicShortcuts(context).any { it.id == QuickAddShortcut.ID })
    }

    @Test
    fun loadNeverChoosesAnUnorderedVaultDirectory() {
        val context = RuntimeEnvironment.getApplication()
        val activeSnapshot = GlanceSnapshot.file(context)
        val arbitraryVault = File(context.filesDir, "vault-b/vault.db.device/${GlanceSnapshot.KEY}")
        val priorActive = activeSnapshot.takeIf(File::isFile)?.readBytes()
        val priorOther = arbitraryVault.takeIf(File::isFile)?.readBytes()
        activeSnapshot.delete()
        arbitraryVault.parentFile?.mkdirs()
        arbitraryVault.writeText("""{"v":1,"title":"Wrong vault","day":"","summary":"","lines":[]}""")
        try {
            assertNull(GlanceSnapshot.load(context))
        } finally {
            activeSnapshot.delete()
            if (priorActive != null) activeSnapshot.writeBytes(priorActive)
            arbitraryVault.delete()
            if (priorOther != null) arbitraryVault.writeBytes(priorOther)
        }
    }
}
