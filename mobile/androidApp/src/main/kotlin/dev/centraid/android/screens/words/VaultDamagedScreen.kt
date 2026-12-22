package dev.centraid.android.screens.words

import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.StateColor
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import centraid.core.v1.Confirm
import dev.centraid.android.kit.ConfirmSheet
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.centraid.android.R
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitPillButton
import dev.centraid.android.kit.centraidResource
import dev.centraid.android.kit.tokenSp
import dev.centraid.design.KitWords
import dev.centraid.android.session.ShellEffects.VaultIssue

@Composable
internal fun VaultDamagedScreen(
    issue: VaultIssue = VaultIssue.Damaged,
    onRestore: () -> Unit,
    onRestoreCopy: (() -> Unit)? = null,
) {
    var confirming by rememberSaveable { mutableStateOf(false) }
    val restoreCopy = onRestoreCopy?.takeIf { issue == VaultIssue.Unavailable }
    val (title, line) = when (issue) {
        VaultIssue.Damaged -> KitWords.VAULT_DAMAGED_TITLE to KitWords.VAULT_DAMAGED_LINE
        VaultIssue.MissingKey -> KitWords.VAULT_KEY_MISSING_TITLE to KitWords.VAULT_KEY_MISSING_LINE
        VaultIssue.Unavailable -> KitWords.VAULT_STORAGE_UNAVAILABLE_TITLE to KitWords.VAULT_STORAGE_UNAVAILABLE_LINE
        VaultIssue.PartialDamage -> KitWords.VAULT_DAMAGED_TITLE to KitWords.VAULT_PARTIAL_DAMAGE
        VaultIssue.PartialUnavailable -> KitWords.VAULT_PARTIAL_UNAVAILABLE_TITLE to KitWords.VAULT_PARTIAL_UNAVAILABLE
    }
    Column(
        Modifier.fillMaxSize().background(Surface.page).verticalScroll(rememberScrollState()).padding(horizontal = 32.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier.size(64.dp).background(StateColor.Amber.tint, CircleShape),
            contentAlignment = Alignment.Center,
        ) { CentraidIcon("AlertCircle", StateColor.Amber.text, size = 32.dp) }
        Text(
            title,
            modifier = Modifier.padding(top = 16.dp).semantics { heading() }.testTag("vault-damaged-title"),
            color = centraidResource(R.color.centraid_text_ink),
            fontSize = TITLE_SP.sp,
            fontWeight = FontWeight.SemiBold,
            textAlign = TextAlign.Center,
        )
        Text(
            line,
            modifier = Modifier.padding(top = 8.dp).testTag("vault-damaged-line"),
            color = centraidResource(R.color.centraid_text_meta),
            fontSize = tokenSp(R.dimen.centraid_text_row),
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(16.dp))
        WordsCallout(KitWords.VAULT_DAMAGED_SAFE, StateColor.Amber, testTag = "vault-damaged-safe")
        KitPillButton(
            label = when (issue) {
                VaultIssue.Unavailable -> KitWords.RETRY
                VaultIssue.PartialDamage, VaultIssue.PartialUnavailable -> KitWords.VAULT_CONTINUE
                VaultIssue.Damaged, VaultIssue.MissingKey -> KitWords.VAULT_DAMAGED_RESTORE
            },
            onPress = onRestore,
            modifier = Modifier.padding(top = 24.dp),
            testTag = "vault-damaged-restore",
        )
        if (restoreCopy != null) {
            Box(
                Modifier
                    .padding(top = 8.dp)
                    .heightIn(min = 48.dp)
                    .clip(CircleShape)
                    .clickable(role = Role.Button) { confirming = true }
                    .padding(horizontal = 28.dp)
                    .testTag("vault-unavailable-restore"),
                contentAlignment = Alignment.Center,
            ) {
                KitText(KitWords.VAULT_DAMAGED_RESTORE, KitType.Key, Surface.ink)
            }
        }
    }
    if (confirming && restoreCopy != null) {
        ConfirmSheet(
            confirm = Confirm(
                title = KitWords.VAULT_RESTORE_COPY_TITLE,
                body = KitWords.VAULT_RESTORE_COPY_LINE,
                confirm_label = KitWords.VAULT_DAMAGED_RESTORE,
            ),
            onConfirm = {
                confirming = false
                restoreCopy()
            },
            onDismiss = { confirming = false },
            confirmTag = "vault-restore-confirm",
        )
    }
}

private const val TITLE_SP: Int = 24
