package org.centraid.android.kit

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import centraid.core.v1.TransferEvent
import centraid.core.v1.TransferView

/** EXPORT EVERYTHING, drawn from the screen runtime (#1173): one sentence and one key. */
@Composable
public fun TransferScreen(
    view: TransferView,
    onEvent: (TransferEvent) -> Unit,
    onBack: () -> Unit,
) {
    PushedPage(
        title = view.title,
        parentTitle = view.back_label,
        onBack = onBack,
        statusLine = { StatusLine(view.status) },
    ) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            KitText(view.lede, KitType.Row, Surface.meta)
            InkButton(
                label = view.action_label,
                testTag = "transfer-export",
                enabled = !view.busy,
                onPress = { onEvent(TransferEvent()) },
            )
        }
    }
}
