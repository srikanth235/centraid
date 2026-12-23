package dev.centraid.android.screens.backup

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.SetupGuide
import dev.centraid.android.kit.InkButton
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.PushedPage
import dev.centraid.android.kit.Surface
import dev.centraid.android.theme.centraidType
import dev.centraid.design.CentraidGeometry

/** SET UP YOUR COMPUTER (PairSetupGuide): the numbered steps and the one way on. */
@Composable
internal fun SetupGuideView(
    guide: SetupGuide,
    backSpoken: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onReady: () -> Unit,
) {
    PushedPage(title = guide.title, parentTitle = "", backSpoken = backSpoken, onBack = onBack, modifier = modifier) {
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = CentraidGeometry.PAGE_ANDROID_MARGIN.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(CardRadius)).background(Surface.card)) {
                guide.steps.forEachIndexed { index, step ->
                    if (index > 0) HorizontalDivider(Modifier.padding(start = 48.dp), KitGeometry.HAIRLINE, Surface.border)
                    Row(
                        Modifier.fillMaxWidth().padding(12.dp).semantics(mergeDescendants = true) { },
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(Modifier.size(24.dp).background(Surface.fill, CircleShape), contentAlignment = Alignment.Center) {
                            Text("${index + 1}", style = centraidType("annotLabel"), color = Surface.ink)
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(step.title, style = centraidType("body"), color = Surface.ink)
                            Text(step.detail, style = centraidType("annotLabel"), color = Surface.meta)
                        }
                    }
                }
            }
            InkButton(label = guide.ready_label, testTag = "setup-ready", onPress = onReady)
        }
    }
}
