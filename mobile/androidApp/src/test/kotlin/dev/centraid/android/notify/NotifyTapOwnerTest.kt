package dev.centraid.android.notify

import android.content.Intent
import android.net.Uri
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class NotifyTapOwnerTest {
    @Test
    fun notificationOpenRequiresPresentMatchingOwnerButOrdinaryDeepLinksRemainUnbound() {
        assertTrue(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "", ""), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "", "alert|x"), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "vault-a", "alert|x"), "vault-b"))
        assertTrue(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x", "vault-a", "alert|x"), "vault-a"))
        assertFalse(NotifyTaps.mayOpen(NotifyTaps.OwnedDeepLink("centraid://open/people/x?owner_vault_id=vault-b", "vault-a", "alert|x", ownerVerified = false), "vault-a"))
    }

    @Test
    fun oldOwnerQuickAddTapIsNotReplayedIntoTheNewFrontVault() {
        val intent = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("centraid://open/task/new?owner_vault_id=vault-a"),
        )
        NotifyTaps.note(intent)
        val tap = NotifyTaps.takeDeepLink() ?: error("owner-bound shortcut tap is queued")

        assertFalse(NotifyTaps.mayOpen(tap, "vault-b"))
        assertTrue(NotifyTaps.mayOpen(tap, "vault-a"))
    }
}
