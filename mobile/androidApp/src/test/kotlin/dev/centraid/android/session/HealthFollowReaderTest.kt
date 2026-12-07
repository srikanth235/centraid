package dev.centraid.android.session

import androidx.health.connect.client.aggregate.AggregationResult
import androidx.health.connect.client.aggregate.AggregationResultGroupedByPeriod
import androidx.health.connect.client.permission.HealthPermission
import androidx.health.connect.client.records.BloodGlucoseRecord
import androidx.health.connect.client.records.BloodPressureRecord
import androidx.health.connect.client.records.ExerciseSessionRecord
import androidx.health.connect.client.records.HeartRateRecord
import androidx.health.connect.client.records.HeightRecord
import androidx.health.connect.client.records.SleepSessionRecord
import androidx.health.connect.client.records.StepsRecord
import androidx.health.connect.client.records.metadata.DataOrigin
import androidx.health.connect.client.records.metadata.Device
import androidx.health.connect.client.records.metadata.Metadata
import androidx.health.connect.client.units.BloodGlucose
import androidx.health.connect.client.units.Pressure
import centraid.core.v1.ShellStoreRead
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HealthFollowReaderTest {
    @Test
    fun selectedTypesAndBackgroundPermissionAreRequestedPrecisely() {
        val permissions = HealthFollowReader.permissions(
            ShellStoreRead(system = "health", chosen = listOf("steps"), ask_background = true),
        )
        assertEquals(
            setOf(
                HealthPermission.getReadPermission(StepsRecord::class),
                HealthPermission.getReadPermission(ExerciseSessionRecord::class),
                HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND,
            ),
            permissions,
        )
        assertTrue(HealthPermission.getReadPermission(androidx.health.connect.client.records.WeightRecord::class) !in permissions)
    }

    @Test
    fun stage1And2ReadingPermissionsMapCleanlyToHealthConnectRecords() {
        val permissions = HealthFollowReader.permissions(
            ShellStoreRead(
                system = "health",
                chosen = listOf("blood_pressure", "height_cm", "hrv_sdnn_ms", "workouts"),
                ask_background = false,
            ),
        )
        assertTrue(HealthPermission.getReadPermission(BloodPressureRecord::class) in permissions)
        assertTrue(HealthPermission.getReadPermission(HeightRecord::class) in permissions)
        assertTrue(HealthPermission.getReadPermission(HeartRateRecord::class) in permissions)
        assertTrue(HealthPermission.getReadPermission(ExerciseSessionRecord::class) in permissions)
    }

    @Test
    fun groupedDailyTotalsUseLocalCalendarDaysAcrossDstAndMultipleSources() {
        val first = period("2026-03-08T00:00:00", 1200)
        val second = period("2026-03-09T00:00:00", 800)
        val totals = HealthFollowReader.dailyValues(listOf(first, second))
        assertEquals(mapOf("steps" to "2026-03-08" to 1200.0, "steps" to "2026-03-09" to 800.0), totals)
    }

    @Test
    fun readingsAndWorkoutsEmitStage2FieldsAndZoneOffsets() {
        val offset = ZoneOffset.ofHoursMinutes(5, 30)
        val bp = BloodPressureRecord(
            time = Instant.parse("2026-06-01T08:00:00Z"),
            zoneOffset = offset,
            metadata = Metadata.manualEntryWithId("bp-1", Device(type = Device.TYPE_UNKNOWN)),
            systolic = Pressure.millimetersOfMercury(122.0),
            diastolic = Pressure.millimetersOfMercury(78.0),
        )
        val bpFields = HealthFollowReader.bloodPressureReadingJson(bp, ZoneId.of("UTC")).getJSONObject("fields")
        assertEquals("blood_pressure", bpFields.getString("metric"))
        assertEquals(122.0, bpFields.getDouble("value"), 0.001)
        assertEquals(78.0, bpFields.getDouble("value2"), 0.001)
        assertEquals(330, bpFields.getInt("offset_min"))

        val glucose = BloodGlucoseRecord(
            time = Instant.parse("2026-06-01T07:00:00Z"),
            zoneOffset = ZoneOffset.UTC,
            metadata = Metadata.manualEntryWithId("bg-1", Device(type = Device.TYPE_UNKNOWN)),
            level = BloodGlucose.millimolesPerLiter(5.2),
            relationToMeal = BloodGlucoseRecord.RELATION_TO_MEAL_FASTING,
            specimenSource = BloodGlucoseRecord.SPECIMEN_SOURCE_CAPILLARY_BLOOD,
            mealType = 0,
        )
        val bgFields = HealthFollowReader.glucoseReadingJson(glucose, ZoneId.of("UTC")).getJSONObject("fields")
        assertEquals("fasting", bgFields.getString("context"))
        assertEquals(5.2, bgFields.getDouble("value"), 0.001)

        val workout = ExerciseSessionRecord(
            startTime = Instant.parse("2026-06-01T06:00:00Z"),
            startZoneOffset = offset,
            endTime = Instant.parse("2026-06-01T06:30:00Z"),
            endZoneOffset = offset,
            metadata = Metadata.manualEntryWithId("ex-1", Device(type = Device.TYPE_WATCH)),
            exerciseType = ExerciseSessionRecord.EXERCISE_TYPE_RUNNING,
        )
        val workoutFields = HealthFollowReader.workoutJson(
            record = workout,
            zone = ZoneId.of("UTC"),
            distanceMeters = 5_000.0,
            energyKcal = 320.5,
            heartBpm = 152.0,
            climbMeters = 45.0,
        ).getJSONObject("fields")
        assertEquals(330, workoutFields.getInt("offset_min"))
        assertEquals(5_000.0, workoutFields.getDouble("distance_m"), 0.001)
        assertEquals(320.5, workoutFields.getDouble("energy_kcal"), 0.001)
        assertEquals(152.0, workoutFields.getDouble("heart_bpm"), 0.001)
        assertEquals(45.0, workoutFields.getDouble("climb_m"), 0.001)
    }

    @Test
    fun sleepStageTotalsBreakDownCoreDeepRemAwakeAndInBedMinutes() {
        val start = Instant.parse("2026-06-01T23:00:00Z")
        val sleep = SleepSessionRecord(
            startTime = start,
            startZoneOffset = ZoneOffset.UTC,
            endTime = start.plusSeconds(3_600),
            endZoneOffset = ZoneOffset.UTC,
            metadata = Metadata.manualEntryWithId("slp-1", Device(type = Device.TYPE_WATCH)),
            title = null,
            notes = null,
            stages = listOf(
                SleepSessionRecord.Stage(start, start.plusSeconds(1_200), SleepSessionRecord.STAGE_TYPE_LIGHT),
                SleepSessionRecord.Stage(start.plusSeconds(1_200), start.plusSeconds(2_400), SleepSessionRecord.STAGE_TYPE_DEEP),
                SleepSessionRecord.Stage(start.plusSeconds(2_400), start.plusSeconds(3_000), SleepSessionRecord.STAGE_TYPE_REM),
                SleepSessionRecord.Stage(start.plusSeconds(3_000), start.plusSeconds(3_600), SleepSessionRecord.STAGE_TYPE_AWAKE),
            ),
        )
        val chosen = setOf("sleep_core_min", "sleep_deep_min", "sleep_rem_min", "sleep_awake_min", "sleep_in_bed_min")
        val totals = HealthFollowReader.sleepStageTotals(listOf(sleep), chosen, ZoneId.of("UTC"))
        assertEquals(20.0, totals["sleep_core_min" to "2026-06-02"]!!, 0.001)
        assertEquals(20.0, totals["sleep_deep_min" to "2026-06-02"]!!, 0.001)
        assertEquals(10.0, totals["sleep_rem_min" to "2026-06-02"]!!, 0.001)
        assertEquals(10.0, totals["sleep_awake_min" to "2026-06-02"]!!, 0.001)
        assertEquals(60.0, totals["sleep_in_bed_min" to "2026-06-02"]!!, 0.001)
    }

    private fun period(start: String, steps: Long) = AggregationResultGroupedByPeriod(
        AggregationResult(
            longValues = mapOf(StepsRecord.COUNT_TOTAL.metricKey to steps),
            doubleValues = emptyMap(),
            dataOrigins = setOf(DataOrigin("wearable-a"), DataOrigin("wearable-b")),
        ),
        LocalDateTime.parse(start),
        LocalDateTime.parse(start).plusDays(1),
        false,
    )
}
