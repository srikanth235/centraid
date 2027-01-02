package org.centraid.android.kit

import android.content.Context
import android.content.ContextWrapper
import android.content.res.Configuration
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.centraid.android.R
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "night", sdk = [34])
class SchemeColorsTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun repeatedColorLookupsCreateJustOneOverrideForTheOtherScheme() {
        var creations = 0
        val host = object : ContextWrapper(rule.activity) {
            override fun createConfigurationContext(overrideConfiguration: Configuration): Context {
                creations++
                return super.createConfigurationContext(overrideConfiguration)
            }
        }
        val colors = SchemeColors(host)
        repeat(100) {
            colors.color(R.color.centraid_surface_page, night = false)
            colors.color(R.color.centraid_text_ink, night = true)
        }
        assertEquals(1, creations)
    }

    @Test
    fun lightAppearanceAndDarkStageShareTheResolverAndKeepTheHostContext() {
        var dark by mutableStateOf(false)
        lateinit var colors: SchemeColors
        lateinit var stageColors: SchemeColors
        lateinit var host: Context
        lateinit var stageHost: Context
        var page = Color.Unspecified
        var stage = Color.Unspecified
        rule.setContent {
            host = LocalContext.current
            CentraidTheme(dark = dark) {
                colors = requireNotNull(LocalSchemeColors.current)
                page = Surface.page
                StageScheme(true) {
                    stageColors = requireNotNull(LocalSchemeColors.current)
                    stageHost = LocalContext.current
                    stage = Surface.page
                }
            }
        }
        rule.runOnIdle {
            assertSame(host, stageHost)
            assertSame(colors, stageColors)
            assertTrue(page.luminance() > stage.luminance())
            dark = true
        }
        rule.runOnIdle { assertEquals(stage, page) }
    }

    @Test
    fun configurationChangesReplaceTheResolver() {
        var scale by mutableStateOf(1f)
        lateinit var colors: SchemeColors
        rule.setContent {
            val configuration = Configuration(LocalConfiguration.current).apply { fontScale = scale }
            CompositionLocalProvider(LocalConfiguration provides configuration) {
                CentraidTheme { colors = requireNotNull(LocalSchemeColors.current) }
            }
        }
        val previous = rule.runOnIdle { colors }
        rule.runOnIdle { scale = 1.3f }
        rule.runOnIdle { assertNotSame(previous, colors) }
    }

    @Test
    @Config(qualifiers = "notnight")
    fun recreatedActivityGetsItsOwnForcedDarkResolver() {
        lateinit var colors: SchemeColors
        var page = Color.Unspecified
        fun show() {
            rule.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    CentraidTheme(dark = true) {
                        colors = requireNotNull(LocalSchemeColors.current)
                        page = Surface.page
                    }
                }
            }
            rule.waitForIdle()
        }
        show()
        val previous = colors
        val initialPage = page
        rule.activityRule.scenario.recreate()
        show()
        assertNotSame(previous, colors)
        assertEquals(initialPage, page)
        assertTrue(page.luminance() < Color.Gray.luminance())
    }
}
