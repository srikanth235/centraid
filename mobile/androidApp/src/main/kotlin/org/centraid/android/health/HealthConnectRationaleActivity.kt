package org.centraid.android.health

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Alignment
import org.centraid.android.kit.AppMark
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.centraid.android.MainActivity
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitText
import org.centraid.android.kit.LocalAppAccentId
import org.centraid.android.kit.Surface
import org.centraid.android.theme.CentraidTheme
import org.centraid.design.KitWords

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
                            .padding(horizontal = 20.dp),
                    ) {
                        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                            Row(
                                Modifier.padding(top = 24.dp, bottom = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(14.dp),
                            ) {
                                AppMark("health", size = 44.dp, radius = 14.dp)
                                KitText(
                                    KitWords.HEALTH_CONNECT_RATIONALE_TITLE,
                                    KitType.Title,
                                    Surface.ink,
                                    Modifier.weight(1f),
                                )
                            }
                            Column(
                                Modifier
                                    .padding(top = 16.dp)
                                    .fillMaxWidth()
                                    .background(Surface.card, RoundedCornerShape(KitGeometry.RADIUS))
                                    .border(1.dp, Surface.border, RoundedCornerShape(KitGeometry.RADIUS))
                                    .padding(20.dp),
                                verticalArrangement = Arrangement.spacedBy(14.dp),
                            ) {
                                KitText(KitWords.FIRST_OPEN_HEALTH_CONNECT, KitType.Key, Surface.ink)
                                KitText(KitWords.FOLLOW_HEALTH_NOTE, KitType.Row, Surface.body)
                            }
                        }
                        InkButton(
                            label = KitWords.HEALTH_CONNECT_RATIONALE_CONTINUE,
                            testTag = "health-connect-rationale-continue",
                            modifier = Modifier.padding(top = 16.dp, bottom = 16.dp),
                            onPress = ::returnToHealth,
                        )
                    }
                }
            }
        }
    }

    private fun returnToHealth() {
        startActivity(
            Intent(
                Intent.ACTION_VIEW,
                Uri.parse("centraid://open/health"),
                this,
                MainActivity::class.java,
            ).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        )
        finish()
    }
}
