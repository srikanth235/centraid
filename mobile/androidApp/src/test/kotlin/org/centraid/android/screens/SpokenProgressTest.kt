package org.centraid.android.screens

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.test.hasProgressBarRangeInfo
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import centraid.core.v1.BackupCard
import centraid.core.v1.BackupHomeData
import centraid.core.v1.BackupHomeState
import centraid.core.v1.PageState
import centraid.core.v1.SetupGuide
import centraid.core.v1.SetupStep
import org.centraid.android.screens.backup.BackupHomeScreen
import org.centraid.android.screens.backup.SetupGuideView
import org.centraid.android.theme.CentraidTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SpokenProgressTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun theBackupBarSaysWhatItIsAndHowFarItGot() {
        val card = BackupCard(title = "Backing up", running = true, progress_known = true, progress_fraction = 0.4f)
        rule.setContent {
            CentraidTheme(dark = false) {
                BackupHomeScreen(BackupHomeState(page = PageState(), data_ = BackupHomeData(card = card)), {}, {})
            }
        }
        rule.onNode(hasContentDescription("Backing up") and hasProgressBarRangeInfo(ProgressBarRangeInfo(0.4f, 0f..1f))).assertExists()
    }

    @Test
    fun aSetupStepIsSpokenWithItsNumber() {
        val guide = SetupGuide(
            title = "Set up your computer",
            steps = listOf(SetupStep(title = "Install the program", detail = "On your computer."), SetupStep(title = "Start it")),
        )
        rule.setContent { CentraidTheme(dark = false) { SetupGuideView(guide, "Back", {}) {} } }
        rule.onNode(hasText("1") and hasText("Install the program")).assertExists()
        rule.onNode(hasText("2") and hasText("Start it")).assertExists()
    }
}
