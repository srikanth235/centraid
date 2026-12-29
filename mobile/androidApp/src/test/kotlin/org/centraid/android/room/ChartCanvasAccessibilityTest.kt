package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import org.centraid.design.KitWords
import centraid.core.v1.RoomChart
import centraid.core.v1.RoomChartMark
import centraid.core.v1.RoomChartPoint
import centraid.core.v1.RoomChartSeries
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class ChartCanvasAccessibilityTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun equalTimeBarsAreHitAtTheirPlottedHeightWithSeparatePositiveAndNegativeStacks() {
        fun bar(id: String, value: Double) = RoomChartSeries(
            mark = RoomChartMark.ROOM_CHART_MARK_BAR,
            stack = "total",
            points = listOf(RoomChartPoint(id = id, x = 1.0, y = value)),
        )
        val chart = RoomChart(series = listOf(bar("base", 8.0), bar("debit", -8.0), bar("top", 2.0), bar("bottom", -2.0)))
        val domain = computeDomain(chart)
        fun at(value: Double) = findNearestPoint(
            chart, domain,
            touchX = 50f, touchY = (1f - domain.yFraction(value)) * 100f,
            widthPx = 100f, heightPx = 100f,
            insetPx = 0f, vPadPx = 0f,
        )
        assertEquals("base", at(8.0))
        assertEquals("top", at(10.0))
        assertEquals("debit", at(-8.0))
        assertEquals("bottom", at(-10.0))
    }

    @Test
    fun aSmallAmountDrawsABarAndNothingDrawsNone() {
        assertEquals(listOf(true, true, false), listOf(0.01, -0.01, 0.0).map(::drawsBar))
    }

    @Test
    fun aBarStillRunningIsLighterThanAFinishedOne() {
        val running = barStrength(running = true, faded = false)
        assertTrue(running < barStrength(running = false, faded = false))
        assertTrue(running > barStrength(running = true, faded = true))
    }

    @Test
    fun chartActionsMoveBetweenPointsAndAnnounceMonthSeriesAndAmount() {
        val chart = RoomChart(
            selector_id = "cashflow-chart",
            summary = "In and Out · last 6 months",
            series = listOf(
                RoomChartSeries(
                    id = "inflow:INR",
                    label = "In",
                    points = listOf(
                        RoomChartPoint(
                            id = "in:2026-10",
                            x = 0.0,
                            y = 100.0,
                            x_label = "Oct 2026",
                            y_label = "In · ₹100",
                            a11y_label = "Oct 2026 In: ₹100",
                        ),
                    ),
                ),
                RoomChartSeries(
                    id = "outflow:INR",
                    label = "Out",
                    points = listOf(
                        RoomChartPoint(
                            id = "out:2026-10",
                            x = 0.0,
                            y = 50.0,
                            x_label = "Oct 2026",
                            y_label = "Out · ₹50",
                            a11y_label = "Oct 2026 Out: ₹50",
                        ),
                    ),
                ),
            ),
        )
        val selected = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                ChartCanvas(chart, onCanvas = { selected += requireNotNull(it.chart_scrub).point_id })
            }
        }

        val chartNode = rule.onNodeWithTag("cashflow-chart")
        fun selectPoint(label: String) {
            rule.runOnIdle {
                val actions = chartNode.fetchSemanticsNode().config[SemanticsActions.CustomActions]
                val action = actions.first { it.label == label }
                assertTrue(action.action())
            }
        }
        fun assertSpokenContains(expected: String) {
            rule.runOnIdle {
                val descriptions = chartNode.fetchSemanticsNode().config[SemanticsProperties.ContentDescription]
                assertTrue(descriptions.any { it.contains(expected) })
            }
        }
        selectPoint(KitWords.CHART_NEXT_POINT)
        assertSpokenContains("Oct 2026 In: ₹100")
        selectPoint(KitWords.CHART_NEXT_POINT)
        assertSpokenContains("Oct 2026 Out: ₹50")
        selectPoint(KitWords.CHART_PREVIOUS_POINT)
        assertSpokenContains("Oct 2026 In: ₹100")
        rule.runOnIdle {
            assertEquals(listOf("in:2026-10", "out:2026-10", "in:2026-10"), selected)
        }
    }
}
