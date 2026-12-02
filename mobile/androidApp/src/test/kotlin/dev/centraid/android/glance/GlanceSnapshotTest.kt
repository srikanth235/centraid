package dev.centraid.android.glance

import android.app.PendingIntent
import android.content.Intent
import android.net.Uri
import androidx.core.content.pm.ShortcutManagerCompat
import dev.centraid.design.KitWords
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
            """{"v":1,"title":"Today","day":"","summary":"","quick_add_url":"$url","lines":[]}""",
        )!!

        RemindersWidget.Draw.wide(context, snapshot, now = 0L)

        val intent = PendingIntent.getActivity(
            context,
            GlanceWidgets.SLOT_ADD,
            Intent(Intent.ACTION_VIEW, Uri.parse(url), context, dev.centraid.android.MainActivity::class.java),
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
            """{"v":1,"title":"Today","quick_add_url":"$url","lines":[]}""",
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
            """{"v":1,"quick_add_url":"centraid://open/task/new?owner_vault_id=vault-a"}""",
        )!!
        QuickAddShortcut.refresh(context, bound)
        assertTrue(ShortcutManagerCompat.getDynamicShortcuts(context).any { it.id == QuickAddShortcut.ID })

        val unbound = GlanceSnapshot.parse(
            """{"v":1,"quick_add_url":"centraid://open/task/new"}""",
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
