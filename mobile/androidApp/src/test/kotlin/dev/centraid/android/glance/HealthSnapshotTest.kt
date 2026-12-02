package dev.centraid.android.glance

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HealthSnapshotTest {
    private val sample = """
        {"v":1,"title":"Health","day":"2026-11-11","summary":"Today’s activity",
         "refresh_after_ms":500,"stale_title":"Not updated today","stale_sentence":"Refresh Health","open":"centraid://open/health",
         "metrics":[{"metric":"steps","value":8412,"unit":"steps","label":"8,412 steps"},
                    {"metric":"sleep_min","value":450,"unit":"min","label":"7h 30m"},
                    {"metric":"weight","value":"72.4","unit":"kg","label":""}],
         "lines":[{"text":"Walk in the park","url":"centraid://open/workout/w1","kind":"workout"}],
         "future_key":1}
    """.trimIndent()

    @Test
    fun parsesRustOwnedHealthWidgetSnapshot() {
        val snapshot = HealthSnapshot.parse(sample)
        assertNotNull(snapshot)
        snapshot!!
        assertEquals("Health", snapshot.title)
        assertEquals("2026-11-11", snapshot.day)
        assertEquals("Today’s activity", snapshot.summary)
        assertEquals("centraid://open/health", snapshot.open)
        assertEquals(listOf("steps", "sleep_min", "weight"), snapshot.metrics.map { it.metric })
        assertEquals("8,412 steps", snapshot.metrics[0].text)
        assertEquals("7h 30m", snapshot.metrics[1].text)
        assertEquals("72.4 kg", snapshot.metrics[2].text)
        assertEquals("centraid://open/workout/w1", snapshot.lines.single().url)
        assertEquals(false, snapshot.stale(499L))
        assertEquals(true, snapshot.stale(500L))
        assertEquals("Not updated today", snapshot.staleTitle)
    }

    @Test
    fun rejectsWrongVersionOrMalformedJson() {
        assertNull(HealthSnapshot.parse(sample.replace("\"v\":1", "\"v\":2")))
        assertNull(HealthSnapshot.parse("{"))
        assertNull(HealthSnapshot.parse("{\"version\":1}"))
    }
}
