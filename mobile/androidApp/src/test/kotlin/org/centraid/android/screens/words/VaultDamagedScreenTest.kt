package org.centraid.android.screens.words

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.espresso.Espresso
import org.centraid.android.session.ShellEffects.VaultIssue
import org.centraid.android.theme.CentraidTheme
import org.centraid.design.KitWords
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class VaultDamagedScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var retried = 0
    private var restored = 0

    private fun show(issue: VaultIssue, restorable: Boolean = true) {
        rule.setContent {
            CentraidTheme(dark = false) {
                VaultDamagedScreen(issue, { retried++ }, if (restorable) { { restored++ } } else null)
            }
        }
    }

    @Test
    fun anUnavailableVaultAsksBeforeRestoringAndCancelChangesNothing() {
        show(VaultIssue.Unavailable)
        rule.onNodeWithTag("vault-unavailable-restore").performClick()
        rule.onNodeWithText(KitWords.VAULT_RESTORE_COPY_TITLE).assertIsDisplayed()
        rule.onNodeWithText(KitWords.VAULT_RESTORE_COPY_LINE).assertIsDisplayed()
        rule.onNodeWithTag("confirm-cancel").performClick()
        rule.onNodeWithText(KitWords.VAULT_RESTORE_COPY_TITLE).assertDoesNotExist()
        assertEquals(0 to 0, retried to restored)

        rule.onNodeWithTag("vault-unavailable-restore").performClick()
        rule.onNodeWithTag("vault-restore-confirm").performClick()
        assertEquals(0 to 1, retried to restored)
    }

    @Test
    fun backOnTheSheetMeansCancel() {
        show(VaultIssue.Unavailable)
        rule.onNodeWithTag("vault-unavailable-restore").performClick()
        rule.waitForIdle()
        Espresso.pressBack()
        rule.onNodeWithText(KitWords.VAULT_RESTORE_COPY_TITLE).assertDoesNotExist()
        assertEquals(0, restored)
    }

    @Test
    fun tryAgainStillRetries() {
        show(VaultIssue.Unavailable)
        rule.onNodeWithTag("vault-damaged-restore").performClick()
        assertEquals(1 to 0, retried to restored)
    }

    @Test
    fun aPageWithoutARestoreAnswerDrawsOneButton() {
        show(VaultIssue.Unavailable, restorable = false)
        rule.onNodeWithTag("vault-unavailable-restore").assertDoesNotExist()
    }

    @Test
    fun otherVaultPagesNeverOfferASeparateCopy() {
        show(VaultIssue.PartialUnavailable)
        rule.onNodeWithTag("vault-unavailable-restore").assertDoesNotExist()
    }
}
