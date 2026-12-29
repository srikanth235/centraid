package org.centraid.android.session

import android.database.MatrixCursor
import android.net.Uri
import android.provider.CalendarContract
import centraid.core.v1.ShellCalendarKnown
import centraid.core.v1.ShellCalendarWindow
import centraid.core.v1.ShellStoreRead
import org.centraid.android.kit.PhoneOrigins
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZoneOffset
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

private const val DAY = 86_400_000L

private data class Row(
    val id: Long,
    val start: Long,
    val end: Long? = start + 3_600_000L,
    val duration: String? = null,
    val zone: String? = "UTC",
    val allDay: Boolean = false,
    val rule: String? = null,
    val uid: String? = null,
    val calendar: Long = 1L,
    val deleted: Boolean = false,
    val syncId: String? = null,
    val originalId: Long? = null,
    val originalAt: Long? = null,
    val listed: Boolean = true,
)

private class Store(
    var rows: List<Row> = emptyList(),
    var calendars: List<Long> = listOf(1L),
    var unsynced: Set<Long> = emptySet(),
    var onLookup: () -> Unit = {},
    var failLookup: Boolean = false,
) {
    var lookups = 0

    val query: PhoneStoreQuery = { uri, projection, selection, args, _ -> answer(uri, projection, selection, args) }

    private fun answer(uri: Uri, projection: Array<String>, selection: String?, args: Array<String>?): MatrixCursor? {
        val cursor = MatrixCursor(projection)
        when {
            uri == CalendarContract.Calendars.CONTENT_URI -> calendars.forEach { id ->
                if (projection.size == 3) {
                    cursor.addRow(arrayOf<Any?>(id, "com.example", if (id in unsynced) 0 else 1))
                } else {
                    cursor.addRow(arrayOf<Any?>(id, "Calendar $id", "com.example", "member", "cal-$id", null))
                }
            }
            uri == CalendarContract.Events.CONTENT_URI && selection!!.startsWith(CalendarContract.Events.CALENDAR_ID) ->
                rows.filter { it.listed && !it.deleted && it.calendar == args!![0].toLong() }.forEach { r ->
                    cursor.addRow(
                        arrayOf<Any?>(
                            r.id, "Event ${r.id}", r.start, r.end, r.duration, r.zone, if (r.allDay) 1 else 0, "", "",
                            r.rule, 0, r.uid, 0, null, 0, 1, null, r.originalId, null, r.originalAt, r.syncId,
                        ),
                    )
                }
            uri == CalendarContract.Events.CONTENT_URI -> {
                lookups++
                onLookup()
                if (failLookup) return null
                val column = selection!!.substringBefore(" IN ")
                val wanted = args!!.toSet()
                rows.filter {
                    when (column) {
                        CalendarContract.Events._ID -> it.id.toString() in wanted
                        CalendarContract.Events.UID_2445 -> it.uid in wanted
                        else -> it.syncId in wanted
                    }
                }.forEach { r ->
                    val deleted = if (r.deleted) 1 else 0
                    if (projection.size == 2) {
                        cursor.addRow(arrayOf<Any?>(r.syncId, deleted))
                    } else {
                        cursor.addRow(arrayOf<Any?>(r.id, r.uid, deleted, r.syncId))
                    }
                }
            }
            uri.toString().startsWith(CalendarContract.Instances.CONTENT_URI.toString()) ->
                rows.filter { it.rule != null }.forEach { cursor.addRow(arrayOf<Any?>(it.id, it.start)) }
            else -> error("Unexpected Calendar provider URI: $uri")
        }
        return cursor
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FollowCalendarTest {
    private val today = LocalDate.now().atStartOfDay().toInstant(ZoneOffset.UTC).toEpochMilli()
    private fun day(offset: Long) = LocalDate.now().plusDays(offset)
    private fun utc(offset: Long) = day(offset).atStartOfDay().toInstant(ZoneOffset.UTC).toEpochMilli()

    private fun ref(calendar: Long = 1L) =
        "calendar:" + PhoneOrigins.calendarKey("com.example", "member", null, calendar)

    private fun read(store: Store, vararg known: String, zone: String = "UTC"): JSONArray = JSONObject(
        FollowReaders.calendar(
            RuntimeEnvironment.getApplication(),
            ShellStoreRead(
                days_back = 7,
                days_on = 62,
                calendar_known = if (known.isEmpty()) emptyList() else listOf(ShellCalendarKnown(ref(), known.toList())),
            ),
            ZoneId.of(zone),
            store.query,
        ),
    ).getJSONArray("snapshots")

    private fun gone(snapshots: JSONArray): List<String> = (0 until snapshots.length()).flatMap { index ->
        val ids = snapshots.getJSONObject(index).optJSONArray("gone") ?: JSONArray()
        (0 until ids.length()).map(ids::getString)
    }

    private fun fields(snapshots: JSONArray) =
        snapshots.getJSONObject(0).getJSONArray("records").getJSONObject(0).getJSONObject("fields")

    private fun allDay(row: Row, zone: String) = fields(read(Store(listOf(row)), zone = zone))

    @Test
    fun absoluteCalendarDaysUseTheViewingZoneAndIncludeTheWholeLastDay() {
        for ((date, name, hours) in listOf(
            Triple("2020-03-08", "America/New_York", 23L),
            Triple("2030-11-03", "America/New_York", 25L),
            Triple("2032-02-29", "Pacific/Kiritimati", 24L),
        )) {
            val zone = ZoneId.of(name)
            val day = LocalDate.parse(date)
            val start = day.atStartOfDay(zone).toInstant().toEpochMilli()
            val end = start + hours * 3_600_000L
            val store = Store(listOf(Row(1, start, rule = "FREQ=DAILY")))
            var instances: List<String>? = null
            val response = FollowReaders.calendar(
                RuntimeEnvironment.getApplication(),
                ShellStoreRead(calendar_window = ShellCalendarWindow(first_day = date, last_day = date, zone = name)),
                zone,
            ) { uri, columns, selection, args, order ->
                if (uri.toString().startsWith(CalendarContract.Instances.CONTENT_URI.toString())) {
                    instances = uri.pathSegments.takeLast(2)
                }
                store.query(uri, columns, selection, args, order)
            }
            assertEquals(listOf(start.toString(), end.toString()), instances)
            assertTrue(JSONObject(response).getJSONArray("snapshots").getJSONObject(0).getString("since").startsWith(date))
        }
    }

    @Test
    fun anAllDayEventSaysItsLastDayAndNoZoneEastAndWestOfUtc() {
        val cases = listOf(
            Row(1, utc(3), utc(4), allDay = true) to day(3),
            Row(1, utc(3), utc(6), allDay = true) to day(5),
            Row(1, utc(3), null, allDay = true) to day(3),
            Row(1, utc(3), null, "P1D", allDay = true) to day(3),
            Row(1, utc(3), null, "P3D", allDay = true) to day(5),
            Row(1, utc(3), null, "P172800S", allDay = true) to day(4),
        )
        for (zone in listOf("Asia/Kolkata", "America/Los_Angeles", "Pacific/Kiritimati", "UTC")) {
            for ((row, last) in cases) {
                val said = allDay(row, zone)
                assertEquals("all-day", said.getString("timing"))
                assertTrue(said.isNull("zone"))
                assertEquals(day(3).toString(), said.getString("starts"))
                assertEquals("$zone $row", last.toString(), said.getString("ends"))
            }
        }
    }

    @Test
    fun aMovedDayOfAnAllDaySeriesSaysItsLastDayAndNoZone() {
        val store = Store(
            listOf(
                Row(1, utc(1), null, "P1D", allDay = true, rule = "FREQ=WEEKLY", syncId = "s"),
                Row(2, utc(10), utc(12), allDay = true, originalId = 1, originalAt = utc(8)),
            ),
        )
        val series = fields(read(store, zone = "America/Los_Angeles"))
        val moved = series.getJSONObject("overrides").getJSONArray("moved").getJSONObject(0)

        assertEquals(day(1).toString(), series.getString("ends"))
        assertEquals(day(8).toString(), moved.getString("original_start"))
        assertEquals(day(10).toString(), moved.getString("starts"))
        assertEquals(day(11).toString(), moved.getString("ends"))
        assertEquals("all-day", moved.getString("timing"))
        assertFalse(moved.has("zone"))
    }

    @Test
    fun aCalendarReadDoesNotCallItselfPartial() {
        val snapshot = read(Store(listOf(Row(1, today)))).getJSONObject(0)

        assertFalse(snapshot.has("complete"))
    }

    @Test
    fun anEventTheStoreNoLongerHoldsIsGone() {
        val store = Store()

        assertEquals(listOf("uid:a", "local:5"), gone(read(store, "uid:a", "local:5")))
    }

    @Test
    fun aRowTheStoreMarksDeletedIsGone() {
        val store = Store(listOf(Row(5, today, deleted = true), Row(6, today, deleted = true, uid = "a", syncId = "x")))

        assertEquals(listOf("uid:a", "local:5"), gone(read(store, "uid:a", "local:5")))
    }

    @Test
    fun anEventMovedOutsideTheWindowIsNotGone() {
        val store = Store(listOf(Row(5, utc(200), uid = "a", listed = false), Row(6, utc(200), listed = false)))

        assertEquals(emptyList<String>(), gone(read(store, "uid:a", "local:6")))
    }

    @Test
    fun anOldEventOrASeriesWithNothingAheadIsNotGone() {
        val store = Store(listOf(Row(5, utc(-90), listed = false), Row(6, utc(120), rule = "FREQ=YEARLY", listed = false)))

        assertEquals(emptyList<String>(), gone(read(store, "local:5", "local:6")))
    }

    @Test
    fun anEventMovedToAnotherCalendarIsNotGone() {
        val listedElsewhere = Store(listOf(Row(5, today, calendar = 2)), calendars = listOf(1L, 2L))
        val heldElsewhere = Store(listOf(Row(5, utc(200), calendar = 9, listed = false)))
        val reinserted = Store(
            listOf(
                Row(5, today, deleted = true, syncId = "server"),
                Row(8, utc(200), calendar = 9, syncId = "server", listed = false),
            ),
        )

        assertEquals(emptyList<String>(), gone(read(listedElsewhere, "local:5")))
        assertEquals(0, listedElsewhere.lookups)
        assertEquals(emptyList<String>(), gone(read(heldElsewhere, "local:5")))
        assertEquals(emptyList<String>(), gone(read(reinserted, "local:5")))
    }

    @Test
    fun aRemovedCalendarProvesNothing() {
        val store = Store(calendars = listOf(2L))

        assertEquals(emptyList<String>(), gone(read(store, "local:5")))
        assertEquals(0, store.lookups)
    }

    @Test
    fun anUnsyncedCalendarProvesNothing() {
        val store = Store(unsynced = setOf(1L))

        assertEquals(emptyList<String>(), gone(read(store, "local:5")))
        assertEquals(0, store.lookups)
    }

    @Test
    fun aProviderThatFailsALookupFailsTheWholeRead() {
        assertThrows(IllegalStateException::class.java) { read(Store(failLookup = true), "local:5") }
    }

    @Test
    fun aCancelledReadFailsTheWholeRead() {
        val store = Store(onLookup = { throw kotlinx.coroutines.CancellationException("left") })

        assertThrows(kotlinx.coroutines.CancellationException::class.java) { read(store, "local:5") }
    }

    @Test
    fun permissionLostMidwayFailsTheWholeRead() {
        val store = Store(onLookup = { throw SecurityException("no READ_CALENDAR") })

        assertThrows(SecurityException::class.java) { read(store, "local:5") }
    }

    @Test
    fun anUnchangedCalendarOfFiveHundredEventsIsAskedNothingById() {
        val store = Store((1L..500L).map { Row(it, today) })
        val known = (1L..500L).map { "local:$it" }.toTypedArray()

        assertEquals(emptyList<String>(), gone(read(store, *known)))
        assertEquals(0, store.lookups)
    }

    @Test
    fun absentEventsAreAskedForInChunks() {
        val store = Store()
        val known = (1L..1_200L).map { "local:$it" }.toTypedArray()

        assertEquals(1_200, gone(read(store, *known)).size)
        assertEquals(3, store.lookups)
    }
}
