package dev.centraid.android.health

import androidx.compose.foundation.layout.width
import androidx.compose.ui.Alignment
import dev.centraid.android.kit.AppMark
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.activity.enableEdgeToEdge
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.compose.setContent
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.centraid.android.MainActivity
import dev.centraid.android.kit.InkButton
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.LocalAppAccentId
import dev.centraid.android.kit.Surface
import dev.centraid.android.theme.CentraidTheme
import dev.centraid.design.KitWords

/** Android's required Health Connect rationale, using the same read-only explanation as Health. */
public class HealthConnectRationaleActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            CentraidTheme {
                CompositionLocalProvider(LocalAppAccentId provides "health") {
                    Column(
                        Modifier
                            .fillMaxSize()
                            .background(Surface.page)
                            .safeDrawingPadding()
                            .padding(horizontal = 20.dp, vertical = 32.dp),
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        Spacer(Modifier.height(24.dp))
                        AppMark("health", size = 64.dp)
                        KitText(KitWords.HEALTH_CONNECT_RATIONALE_TITLE, KitType.Hero, Surface.ink)
                        Column(
                            Modifier
                                .fillMaxWidth()
                                .background(Surface.card, RoundedCornerShape(KitGeometry.RADIUS))
                                .padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            KitText(KitWords.FIRST_OPEN_HEALTH_CONNECT, KitType.Row, Surface.ink)
                            KitText(KitWords.FOLLOW_HEALTH_NOTE, KitType.Row, Surface.meta)
                        }
                        Spacer(Modifier.weight(1f))
                        // Small and trailing, as the board draws it.
                        InkButton(
                            label = KitWords.HEALTH_CONNECT_RATIONALE_CONTINUE,
                            testTag = "health-connect-rationale-continue",
                            modifier = Modifier.align(Alignment.End).width(160.dp),
                            onPress = ::returnToHealthMore,
                        )
                    }
                }
            }
        }
    }

    private fun returnToHealthMore() {
        startActivity(
            Intent(
                Intent.ACTION_VIEW,
                Uri.parse("centraid://open/health/more"),
                this,
                MainActivity::class.java,
            ).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        )
        finish()
    }
}
