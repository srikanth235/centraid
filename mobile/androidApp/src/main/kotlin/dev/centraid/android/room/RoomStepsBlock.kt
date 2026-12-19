package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomSteps
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent

/** "Step 1 of 2": a short pill for each step, the reached ones in the app's ink, and the words after them. */
@Composable
internal fun RoomStepsBlock(steps: RoomSteps, modifier: Modifier = Modifier) {
    val reachedColor = appAccent().text
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
            .semantics(mergeDescendants = true) { contentDescription = steps.label }
            .testTag("block-steps"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(Modifier.clearAndSetSemantics { }, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            repeat(steps.total.toInt()) { index ->
                Box(
                    Modifier
                        .width(22.dp)
                        .height(6.dp)
                        .background(if (index < steps.reached.toInt()) reachedColor else Surface.line, RoundedCornerShape(3.dp)),
                )
            }
        }
        KitText(steps.label, KitType.Meta, Surface.meta, Modifier.clearAndSetSemantics { })
    }
}
